//! Orphans put back or moved to the trash (CORE-038; PDF-R19; Appendix M "Orphans"): the
//! store's put-back over a copy of the fixture workspace, and the fixes and tools through an
//! in-process core.
//!
//! The fixture's crane has the open run `r_20261003_1400`, whose two files are on disk. Moving
//! that run's folder to a name no run has makes an orphan whose every file matches the run; a
//! changed byte or an extra file makes a partial match. Wall-clock durations are failure
//! deadlines only (QA-031).

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use lil_core::events::{EventBus, Op, PlaceComponent, Reporter};
use lil_core::identity::TrustedDirs;
use lil_core::state::{StateDb, StateRegistry, StateScope};
use lil_core::store::{FailPoints, Pending, PutBack, Store, StoreError, Writer, WsPath, fsops};
use lil_core::tools::{ORPHAN_TRASH_REASON, OrphanWork};
use lil_core::workspace::{WorkspaceHub, WorkspaceRef};
use lil_core::{CoreConfig, start_in_thread};
use lil_platform::fs::{FileIdentity, Probe, Share, SystemProbe, VolumeInfo};
use lil_platform::names::LEGACY_WORKSPACE_DIR;
use lil_platform::{Clock, Env};
use lil_protocol::CodeSpec;
use lil_testkit::files::write_file;
use lil_testkit::{
    FakeClock, HandleHolder, RawPipe, SeqIds, TestApp, TestEnv, ensure_built, sha256_bytes,
};
use serde_json::{Value, json};

#[path = "orphans/lock_order.rs"]
mod lock_order;

const ASSET: &str = "projects/sketchbook/assets/chr_paper_crane";
const RUN: &str = "projects/sketchbook/assets/chr_paper_crane/candidates/r_20261003_1400";
const MOVED: &str = "projects/sketchbook/assets/chr_paper_crane/candidates/r_20261003_1400_moved";
const STRAY: &str = "projects/sketchbook/assets/chr_paper_crane/candidates/r_stray";
const FILES: [&str; 2] = ["crane_c.png", "crane_c_cutout.png"];
const DEADLINE: Duration = Duration::from_secs(30);

fn no_fatal() -> Arc<dyn Fn(&str) + Send + Sync> {
    Arc::new(|what: &str| panic!("unexpected fatal report: {what}"))
}

/// `rel` under `root`.
fn at(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_path_buf(), |p, c| p.join(c))
}

fn p(rel: &str) -> WsPath {
    WsPath::parse(rel).unwrap()
}

/// Moves `from` to `to` under `root`, as a person would in Explorer.
#[allow(
    clippy::disallowed_methods,
    reason = "a test moves a folder as a person would"
)]
fn move_dir(root: &Path, from: &str, to: &str) {
    std::fs::rename(at(root, from), at(root, to)).unwrap();
}

/// Every file under `root` but the workspace data folder and `lilith.yaml` (the core records the
/// workspace's id there at its first open), with its hash.
fn files_of(root: &Path) -> BTreeMap<String, String> {
    fn walk(dir: &Path, rel: &str, out: &mut BTreeMap<String, String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            if rel.is_empty() && (name.starts_with('.') || name == "lilith.yaml") {
                continue;
            }
            if entry.file_type().unwrap().is_dir() {
                walk(&entry.path(), &path, out);
            } else {
                out.insert(path, sha256_bytes(&std::fs::read(entry.path()).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, "", &mut out);
    out
}

/// Every report the store's reporting route handed over: `(code, message, data)`.
#[derive(Default)]
struct Reports(Mutex<Vec<(String, String, Value)>>);

impl Reporter for Reports {
    fn report(
        &self,
        code: &CodeSpec,
        _component: PlaceComponent,
        _subject: &str,
        _op: Op<'_>,
        message: &str,
        data: Value,
    ) {
        self.0
            .lock()
            .unwrap()
            .push((code.code.to_string(), message.to_string(), data));
    }

    fn pass(&self, _code: &CodeSpec, _component: PlaceComponent, _subject: &str, _op: Op<'_>) {}
}

impl Reports {
    /// The reports of `code` whose message holds `fragment`: their data.
    fn of(&self, code: &str, fragment: &str) -> Vec<Value> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|(c, m, _)| c == code && m.contains(fragment))
            .map(|(_, _, d)| d.clone())
            .collect()
    }
}

/// The real probe, except that listing the folder `dir` fails (error 5).
#[derive(Debug)]
struct Unlistable(PathBuf);

impl Probe for Unlistable {
    fn identity(&self, path: &Path) -> io::Result<FileIdentity> {
        SystemProbe.identity(path)
    }

    fn volume_info(&self, path: &Path) -> io::Result<VolumeInfo> {
        SystemProbe.volume_info(path)
    }

    fn open_read(&self, path: &Path) -> io::Result<std::fs::File> {
        SystemProbe.open_read(path)
    }

    fn read_dir(&self, dir: &Path) -> io::Result<std::fs::ReadDir> {
        if dir == self.0 {
            return Err(io::Error::from_raw_os_error(5));
        }
        SystemProbe.read_dir(dir)
    }
}

/// The real probe, except that reading the file `fails` fails (error 5); it keeps what was
/// read.
#[derive(Debug, Default)]
struct Reads {
    fails: Option<PathBuf>,
    read: Mutex<Vec<PathBuf>>,
}

impl Probe for Reads {
    fn identity(&self, path: &Path) -> io::Result<FileIdentity> {
        SystemProbe.identity(path)
    }

    fn volume_info(&self, path: &Path) -> io::Result<VolumeInfo> {
        SystemProbe.volume_info(path)
    }

    fn open_read(&self, path: &Path) -> io::Result<std::fs::File> {
        self.read.lock().unwrap().push(path.to_path_buf());
        if self.fails.as_deref() == Some(path) {
            return Err(io::Error::from_raw_os_error(5));
        }
        SystemProbe.open_read(path)
    }
}

/// A copy of the fixture workspace and a store over it, whose reports `reports` keeps.
struct Ws {
    root: PathBuf,
    store: Arc<Store>,
    state: Arc<StateDb>,
    reports: Arc<Reports>,
    _bus: Arc<EventBus>,
    _env: TestEnv,
}

impl Ws {
    /// A store over the same workspace, as its next open makes it, with the put-backs `undone`
    /// since (`None`: Diagnostics can't record one).
    fn reopened(&self, undone: Option<Vec<PutBack>>) -> Store {
        Store::new(
            self.root.clone(),
            self.state.clone(),
            FailPoints::none(),
            FakeClock::new(),
            Arc::new(SeqIds::new()),
            Arc::new(SystemProbe),
        )
        .with_undone_put_backs(undone)
    }
}

fn workspace(name: &str) -> Ws {
    workspace_with(name, |_| Arc::new(SystemProbe))
}

/// [`workspace`], with the probe `probe` makes from the workspace's root.
fn workspace_with(name: &str, probe: impl Fn(&Path) -> Arc<dyn Probe>) -> Ws {
    let env = TestEnv::new();
    let root = std::fs::canonicalize(env.copy_fixture_workspace(name)).unwrap();
    let text = root.to_string_lossy().into_owned();
    let root = PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text));
    let db = env.root().join("local-ws").join("state.db");
    let state = Arc::new(StateDb::open(&db, StateScope::Workspace, no_fatal()).unwrap());
    let clock = FakeClock::new();
    let bus = Arc::new(EventBus::new(clock.clone()));
    let reports = Arc::new(Reports::default());
    bus.set_reporter(&(reports.clone() as Arc<dyn Reporter>));
    let store = Arc::new(
        Store::new(
            root.clone(),
            state.clone(),
            FailPoints::none(),
            clock,
            Arc::new(SeqIds::new()),
            probe(&root),
        )
        .with_machine("testmachine")
        .with_diagnostics(
            bus.diagnostics_sink()
                .at(PlaceComponent::Workspace, "0123456789abcdef"),
        ),
    );
    Ws {
        root,
        store,
        state,
        reports,
        _bus: bus,
        _env: env,
    }
}

/// Changes the last byte of `rel`.
fn change_a_byte(root: &Path, rel: &str) {
    let path = at(root, rel);
    let mut bytes = std::fs::read(&path).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    write_file(&path, &bytes);
}

/// The store's put-back moves an orphan only when every file of it matches, by hash, a free
/// place of one open run; it records every move, and its undo restores the exact earlier state.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-038
async fn put_back_matches_every_hash_of_the_open_run() {
    let ws = workspace("put-back");
    let recorded: Vec<String> = FILES
        .iter()
        .map(|f| sha256_bytes(&std::fs::read(at(&ws.root, &format!("{RUN}/{f}"))).unwrap()))
        .collect();
    move_dir(&ws.root, RUN, MOVED);
    let before = files_of(&ws.root);
    let listed = ws.store.orphans().await.unwrap();
    assert!(listed.contains(&p(MOVED)), "{listed:?}");

    let done = ws.store.put_back_orphan(&p(MOVED), &listed).await.unwrap();
    assert_eq!(
        (done.asset.as_str(), done.run.as_str()),
        (ASSET, "r_20261003_1400")
    );
    assert_eq!(done.moved.len(), 2, "{done:?}");
    for (file, sha) in FILES.iter().zip(&recorded) {
        let m = done
            .moved
            .iter()
            .find(|m| m.to == format!("{RUN}/{file}"))
            .unwrap_or_else(|| panic!("{file}: {done:?}"));
        assert_eq!(m.from, format!("{MOVED}/{file}"));
        assert_eq!(&m.sha256, sha);
        let now = sha256_bytes(&std::fs::read(at(&ws.root, &m.to)).unwrap());
        assert_eq!(&now, sha, "{file} went back unchanged");
    }
    assert_eq!(done.emptied, [MOVED], "the emptied orphan folder goes");
    assert!(!at(&ws.root, MOVED).exists());
    assert!(!ws.store.orphans().await.unwrap().contains(&p(MOVED)));

    ws.store.undo_put_back(&done).await.unwrap();
    assert_eq!(
        files_of(&ws.root),
        before,
        "the undo restores the exact earlier state"
    );
    assert!(
        !at(&ws.root, RUN).exists(),
        "the folder the put-back made goes"
    );
    // An undo that already ran changes nothing more.
    ws.store.undo_put_back(&done).await.unwrap();
    assert_eq!(files_of(&ws.root), before);

    // A path the workspace doesn't list is never moved.
    let refused = ws.store.put_back_orphan(&p(MOVED), &[]).await.unwrap_err();
    assert!(refused.contains("not an orphan"), "{refused}");
    assert_eq!(files_of(&ws.root), before);
}

/// PDF-R19: recovery at a workspace's open puts back an orphan whose every file matches; the
/// put-back is a `done` `orphan_put_back` fix run of the workspace's `store.orphan` finding,
/// which claims it, and undoing the run restores the orphan.
#[test] // spec: CORE-038
fn recovery_puts_back_when_every_hash_matches_and_records_an_undo() {
    let env = TestEnv::new();
    let ids = Arc::new(SeqIds::new());
    let ws = served_workspace(&env, "recovery");
    move_dir(&ws, RUN, MOVED);
    let before = files_of(&ws);
    let core = core_with(&env, &ids);
    let mut pipe = cli_pipe(&env, &ws);

    for file in FILES {
        assert!(
            at(&ws, &format!("{RUN}/{file}")).is_file(),
            "{file} is back"
        );
    }
    assert!(!at(&ws, MOVED).exists());
    let finding = orphan_finding(&mut pipe).expect("a store.orphan finding");
    assert_eq!(finding["state"], "verifying", "{finding}");
    assert_eq!(finding["claim"]["fix"], "orphan_put_back", "{finding}");
    let detail = pipe.tool_ok("diagnostics.finding", json!({"id": finding["id"]}), None);
    let run = &detail["fix_runs"][0];
    assert_eq!(
        (run["fix"].as_str(), run["result"].as_str()),
        (Some("orphan_put_back"), Some("done")),
        "{detail}"
    );
    assert_eq!(run["undo"]["put_back"][0]["orphan"], MOVED, "{run}");

    let undone = pipe.tool_ok(
        "diagnostics.undo",
        json!({"fix_run": run["id"]}),
        Some("k-u"),
    );
    assert_eq!(undone["result"], "undone", "{undone}");
    assert_eq!(
        files_of(&ws),
        before,
        "the undo puts the orphan where it was"
    );

    // The next core leaves it where you put it, listed, and the button still puts it back.
    drop(pipe);
    drop(core);
    let core = core_with(&env, &ids);
    let mut pipe = cli_pipe(&env, &ws);
    assert_eq!(files_of(&ws), before, "recovery doesn't repeat it");
    let finding = orphan_finding(&mut pipe).expect("still listed");
    assert_ne!(finding["state"], "verifying", "{finding}");
    let run = pipe.tool_ok("orphan.put_back", json!({"orphan": MOVED}), Some("k-pb"));
    assert_eq!(run["result"], "done", "{run}");
    assert!(!at(&ws, MOVED).exists());
    drop(pipe);
    drop(core);
}

/// A put-back you made with the button and undid isn't made again by the next open either.
#[test] // spec: CORE-038
fn recovery_leaves_an_orphan_whose_put_back_by_the_button_you_undid() {
    let env = TestEnv::new();
    let ids = Arc::new(SeqIds::new());
    let ws = served_workspace(&env, "button-undone");
    let core = core_with(&env, &ids);
    let mut pipe = cli_pipe(&env, &ws);
    move_dir(&ws, RUN, MOVED);
    let before = files_of(&ws);
    let run = pipe.tool_ok("orphan.put_back", json!({"orphan": MOVED}), Some("k-pb"));
    assert_eq!(run["result"], "done", "{run}");
    let undone = pipe.tool_ok(
        "diagnostics.undo",
        json!({"fix_run": run["id"]}),
        Some("k-u"),
    );
    assert_eq!(undone["result"], "undone", "{undone}");
    assert_eq!(files_of(&ws), before);

    drop(pipe);
    drop(core);
    let _core = core_with(&env, &ids);
    let mut pipe = cli_pipe(&env, &ws);
    assert_eq!(files_of(&ws), before, "recovery doesn't make it again");
    orphan_finding(&mut pipe).expect("still listed");
}

/// The put-backs you undid are recorded in the diagnostics store only. When its file was
/// damaged and replaced, or is gone, alone or with the whole local folder, recovery can't know
/// them: it leaves an orphan that was there before the new file for the button, and puts back
/// one made since.
#[test] // spec: CORE-038, QA-105
#[allow(clippy::disallowed_methods)] // the test damages the store's file
fn recovery_repeats_no_undone_put_back_after_the_store_was_lost() {
    for lost in ["damaged", "gone", "gone with its folder"] {
        let env = TestEnv::new();
        let ids = Arc::new(SeqIds::new());
        let ws = served_workspace(&env, "store-lost");
        let before = undone_at_recovery(&env, &ids, &ws);
        let open = || {
            let core = core_with(&env, &ids);
            (cli_pipe(&env, &ws), core)
        };
        date_orphan(&ws, 1_000_000_000);
        let db = store_file(&env);
        match lost {
            "damaged" => {
                std::fs::write(&db, b"not a database, but text of some length").unwrap();
                // This run is in memory, and sets the file aside.
                drop(open());
            }
            "gone" => std::fs::remove_file(&db).unwrap(),
            _ => std::fs::remove_dir_all(env.env.local_dir()).unwrap(),
        }
        for _ in 0..2 {
            let (mut pipe, _core) = open();
            assert!(db.is_file(), "a new store");
            assert_eq!(files_of(&ws), before, "{lost}: not repeated");
            orphan_finding(&mut pipe).expect("listed for the button");
        }

        // The same files, made since.
        date_orphan(&ws, 4_000_000_000);
        let _open = open();
        assert!(!at(&ws, MOVED).exists(), "put back as before");
        assert!(at(&ws, &format!("{RUN}/{}", FILES[0])).is_file());
    }
}

/// The diagnostics store's file.
fn store_file(env: &TestEnv) -> PathBuf {
    env.env
        .local_dir()
        .join(lil_core::diagnostics::store::STORE_FILE)
}

/// When what the store keeps of the put-backs you undid can't be read, recovery doesn't guess: a
/// moment that isn't one is taken as now, and fix runs with a value that can't be are a damaged
/// file, which Diagnostics shows. Neither stops recovery for good: it still puts back an orphan
/// made since.
#[test] // spec: CORE-038, QA-105
fn recovery_repeats_nothing_when_the_stores_record_is_unreadable() {
    for (unreadable, damaged) in [
        ("INSERT INTO meta VALUES ('replaced_at', 'soon')", false),
        ("INSERT INTO meta VALUES ('replaced_at', X'00ff')", false),
        ("UPDATE fix_runs SET at = 'soon'", true),
        ("UPDATE fix_runs SET result = 'undoneX'", true),
        ("UPDATE fix_runs SET undo = '{'", true),
    ] {
        let env = TestEnv::new();
        let ids = Arc::new(SeqIds::new());
        let ws = served_workspace(&env, "store-unsure");
        let before = undone_at_recovery(&env, &ids, &ws);
        let open = || {
            let core = core_with(&env, &ids);
            (cli_pipe(&env, &ws), core)
        };
        date_orphan(&ws, 1_000_000_000);
        {
            let conn = rusqlite::Connection::open(store_file(&env)).unwrap();
            conn.execute("DELETE FROM fix_runs WHERE ?1", [!damaged])
                .unwrap();
            assert_eq!(conn.execute(unreadable, []).unwrap(), 1);
        }
        for start in 0..2 {
            let (mut pipe, _core) = open();
            assert_eq!(files_of(&ws), before, "{unreadable}: not repeated");
            orphan_finding(&mut pipe).expect("listed for the button");
            let shown = pipe.tool_ok("diagnostics.findings", json!({}), None);
            let shown = shown["findings"].as_array().unwrap().iter();
            let shown = shown
                .filter(|f| f["code"] == "diagnostics.store_unavailable")
                .count();
            let expected = usize::from(damaged && start == 0);
            assert_eq!(shown, expected, "{unreadable}: start {start}");
        }
        date_orphan(&ws, 4_000_000_000);
        let _open = open();
        assert!(!at(&ws, MOVED).exists(), "{unreadable}: put back as before");
    }
}

/// Recovery's put-back of the moved run of `ws`, undone; its files then.
fn undone_at_recovery(env: &TestEnv, ids: &Arc<SeqIds>, ws: &Path) -> BTreeMap<String, String> {
    move_dir(ws, RUN, MOVED);
    let before = files_of(ws);
    let _core = core_with(env, ids);
    let mut pipe = cli_pipe(env, ws);
    let finding = orphan_finding(&mut pipe).expect("recovery put it back");
    let detail = pipe.tool_ok("diagnostics.finding", json!({"id": finding["id"]}), None);
    let run = json!({"fix_run": detail["fix_runs"][0]["id"]});
    pipe.tool_ok("diagnostics.undo", run, Some("k-u"));
    // It is in the file once the undo answered: a core killed now doesn't forget it.
    let kept: String = rusqlite::Connection::open(store_file(env))
        .unwrap()
        .query_row("SELECT result FROM fix_runs", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, "undone");
    assert_eq!(files_of(ws), before);
    before
}

/// Gives the moved run's files the times of a file made at `secs` by the clock.
#[allow(clippy::disallowed_methods)] // the test dates the files
fn date_orphan(ws: &Path, secs: u64) {
    use std::os::windows::fs::FileTimesExt;
    let at_time = SystemTime::UNIX_EPOCH + Duration::from_secs(secs);
    let times = std::fs::FileTimes::new()
        .set_created(at_time)
        .set_modified(at_time);
    for file in FILES {
        let path = at(ws, &format!("{MOVED}/{file}"));
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_times(times).unwrap();
    }
}

/// With the diagnostics store in memory only, a put-back's record would be lost with the core,
/// and its undo with it: recovery puts nothing back. The orphan stays listed, and the button
/// puts it back.
#[test] // spec: CORE-038, QA-105
fn recovery_puts_nothing_back_when_its_record_would_be_lost() {
    let env = TestEnv::new();
    let ws = served_workspace(&env, "memory-only");
    move_dir(&ws, RUN, MOVED);
    let before = files_of(&ws);
    // A diagnostics store of a newer version: it is left alone, and this run's is in memory.
    let store = env
        .env
        .local_dir()
        .join(lil_core::diagnostics::store::STORE_FILE);
    write_file(&store, b"");
    rusqlite::Connection::open(&store)
        .unwrap()
        .execute_batch("CREATE TABLE later (x TEXT); PRAGMA user_version = 99;")
        .unwrap();

    let _core = core(&env);
    let mut pipe = cli_pipe(&env, &ws);
    assert_eq!(files_of(&ws), before, "recovery moved nothing");
    orphan_finding(&mut pipe).expect("listed");
    let run = pipe.tool_ok("orphan.put_back", json!({"orphan": MOVED}), Some("k-pb"));
    assert_eq!(run["result"], "done", "{run}");
    assert!(!at(&ws, MOVED).exists());
}

/// What you undid at one open isn't repeated for the same files alone: with other files at the
/// same path, recovery puts the orphan back again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-038
#[allow(clippy::disallowed_methods)] // the test arranges its own files
async fn recovery_repeats_an_undone_put_back_only_for_other_files() {
    let ws = workspace("undone");
    move_dir(&ws.root, RUN, MOVED);
    let done = ws.store.recover().await.unwrap().put_back;
    assert_eq!(done.len(), 1, "{done:?}");
    ws.store.undo_put_back(&done[0]).await.unwrap();
    let before = files_of(&ws.root);

    let next = ws.reopened(Some(done.clone()));
    let report = next.recover().await.unwrap();
    assert!(report.put_back.is_empty(), "{report:?}");
    assert_eq!(files_of(&ws.root), before);
    assert!(next.orphans().await.unwrap().contains(&p(MOVED)));

    // One of its files gone since: not the orphan whose put-back you undid.
    std::fs::remove_file(at(&ws.root, &format!("{MOVED}/{}", FILES[1]))).unwrap();
    let report = ws.reopened(Some(done)).recover().await.unwrap();
    assert_eq!(report.put_back.len(), 1, "{report:?}");
    assert!(at(&ws.root, &format!("{RUN}/{}", FILES[0])).is_file());
}

/// No file of a put-back, or of its undo, goes through a linked folder, where it would leave
/// the workspace: recovery, the fix and the undo each refuse before the first move.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-038
#[allow(clippy::disallowed_methods)] // the test arranges its own files
async fn nothing_is_put_back_through_a_linked_folder() {
    const LEFT: &str = ".lilith/staging/r_left";
    let ws = workspace("linked");
    let candidates = format!("{ASSET}/candidates");
    let outside = ws.root.parent().unwrap().join("outside");
    // The run's files are a staging leftover, and `candidates` is a folder outside.
    std::fs::create_dir_all(at(&ws.root, ".lilith/staging")).unwrap();
    move_dir(&ws.root, RUN, LEFT);
    let link_candidates = || {
        std::fs::rename(at(&ws.root, &candidates), &outside).unwrap();
        lil_platform::fs::create_junction(&at(&ws.root, &candidates), &outside).unwrap();
    };
    link_candidates();
    let before = files_of(&outside);

    let report = ws.store.recover().await.unwrap();
    assert!(report.put_back.is_empty(), "{report:?}");
    let listed = ws.store.orphans().await.unwrap();
    assert!(listed.contains(&p(LEFT)), "{listed:?}");
    let why = ws
        .store
        .put_back_orphan(&p(LEFT), &listed)
        .await
        .unwrap_err();
    assert!(why.contains("link or junction"), "{why}");
    assert_eq!(files_of(&outside), before, "nothing left the workspace");
    for file in FILES {
        assert!(at(&ws.root, &format!("{LEFT}/{file}")).is_file(), "{file}");
    }

    // The undo of a put-back made before the folder became a link.
    std::fs::remove_dir(at(&ws.root, &candidates)).unwrap();
    std::fs::rename(&outside, at(&ws.root, &candidates)).unwrap();
    let done = ws
        .store
        .put_back_orphan(&p(LEFT), &listed)
        .await
        .expect("no link now");
    link_candidates();
    let before = files_of(&outside);
    let why = ws.store.undo_put_back(&done).await.unwrap_err();
    assert!(
        why.contains("nothing was moved") && why.contains("link or junction"),
        "{why}"
    );
    assert_eq!(files_of(&outside), before);
    assert!(!at(&ws.root, LEFT).exists());
}

/// A file that can't be read once it has moved goes back with the others, as the message says.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-038
async fn a_file_that_cant_be_checked_after_its_move_goes_back() {
    let unreadable = format!("{RUN}/{}", FILES[1]);
    let ws = workspace_with("unchecked", |root| {
        Arc::new(Reads {
            fails: Some(at(root, &unreadable)),
            read: Mutex::default(),
        })
    });
    move_dir(&ws.root, RUN, MOVED);
    let before = files_of(&ws.root);
    let listed = ws.store.orphans().await.unwrap();
    let why = ws
        .store
        .put_back_orphan(&p(MOVED), &listed)
        .await
        .unwrap_err();
    assert!(why.contains("the files moved so far went back"), "{why}");
    assert_eq!(files_of(&ws.root), before);
    assert!(!at(&ws.root, RUN).exists(), "the folder it made goes too");
}

/// Every call to a workspace waits for its recovery: it reads no orphan that can't match, and
/// it leaves the put-backs for the next open while git works, instead of waiting for it.
#[tokio::test(start_paused = true)] // spec: CORE-038, ARCH-083
#[allow(clippy::disallowed_methods)] // the test arranges its own files
async fn recovery_reads_no_orphan_in_vain_and_never_waits_for_git() {
    let reads = Arc::new(Reads::default());
    let ws = workspace_with("quick", |_| reads.clone());
    let read_under = |dir: &str| {
        let dir = at(&ws.root, dir);
        let read = reads.read.lock().unwrap();
        read.iter().filter(|p| p.starts_with(&dir)).count()
    };
    // Every recorded file is in its place, so no orphan can match.
    write_file(&at(&ws.root, &format!("{STRAY}/large.bin")), b"left");
    ws.store.recover().await.unwrap();
    assert_eq!(read_under(STRAY), 0, "read in vain");

    move_dir(&ws.root, RUN, MOVED);
    let lock = at(&ws.root, ".git/index.lock");
    write_file(&lock, b"");
    let before = files_of(&ws.root);
    let start = tokio::time::Instant::now();
    let report = ws.store.recover().await.unwrap();
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "it waited for git"
    );
    assert!(report.put_back.is_empty(), "{report:?}");
    assert_eq!(files_of(&ws.root), before);

    std::fs::remove_file(&lock).unwrap();
    let report = ws.store.recover().await.unwrap();
    assert_eq!(report.put_back.len(), 1, "the next open: {report:?}");
}

/// A partial match stays listed and nothing moves: a changed byte, an extra file, or a place
/// that is taken (never overwritten); recovery leaves it too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-038
async fn partial_match_stays_listed() {
    let ws = workspace("partial");
    move_dir(&ws.root, RUN, MOVED);
    change_a_byte(&ws.root, &format!("{MOVED}/crane_c_cutout.png"));
    let before = files_of(&ws.root);
    let listed = ws.store.orphans().await.unwrap();
    let why = ws
        .store
        .put_back_orphan(&p(MOVED), &listed)
        .await
        .unwrap_err();
    assert!(why.contains("stays listed"), "{why}");
    assert_eq!(files_of(&ws.root), before, "a changed byte: nothing moved");
    let report = ws.store.recover().await.unwrap();
    assert!(report.put_back.is_empty(), "{report:?}");
    assert_eq!(files_of(&ws.root), before);
    assert!(ws.store.orphans().await.unwrap().contains(&p(MOVED)));

    // A place that is taken is never overwritten.
    change_a_byte(&ws.root, &format!("{MOVED}/crane_c_cutout.png"));
    write_file(
        &at(&ws.root, &format!("{RUN}/crane_c.png")),
        b"someone else's file",
    );
    let before = files_of(&ws.root);
    let why = ws
        .store
        .put_back_orphan(&p(MOVED), &listed)
        .await
        .unwrap_err();
    assert!(why.contains("free"), "{why}");
    assert_eq!(files_of(&ws.root), before, "a taken place: nothing moved");
    let report = ws.store.recover().await.unwrap();
    assert!(report.put_back.is_empty(), "{report:?}");
    assert_eq!(files_of(&ws.root), before);
    assert_eq!(
        std::fs::read(at(&ws.root, &format!("{RUN}/crane_c.png"))).unwrap(),
        b"someone else's file"
    );

    // An extra file no run recorded (the place is free again: the other file moved away).
    move_dir(&ws.root, RUN, &format!("{ASSET}/candidates/r_other"));
    write_file(
        &at(&ws.root, &format!("{MOVED}/notes.txt")),
        b"a human note",
    );
    let before = files_of(&ws.root);
    let listed = ws.store.orphans().await.unwrap();
    let why = ws
        .store
        .put_back_orphan(&p(MOVED), &listed)
        .await
        .unwrap_err();
    assert!(why.contains("stays listed"), "{why}");
    assert_eq!(files_of(&ws.root), before, "an extra file: nothing moved");
}

/// `workspace.doctor` closes the `store.orphan` finding when it lists no orphan, but only when
/// it looked at every asset: one whose manifest can't be read may still have its orphan.
#[test] // spec: CORE-038, QA-114
fn a_doctor_that_skips_an_asset_leaves_the_finding_open() {
    let env = TestEnv::new();
    let ws = served_workspace(&env, "doctor");
    write_file(&at(&ws, &format!("{STRAY}/left.png")), b"left by a crash");
    let _core = core(&env);
    let mut pipe = cli_pipe(&env, &ws);
    let id = orphan_finding(&mut pipe).expect("a store.orphan finding")["id"].clone();
    let mut state_after_doctor = |key: &str| {
        pipe.tool_ok("workspace.doctor", json!({"fix": false}), Some(key));
        let detail = pipe.tool_ok("diagnostics.finding", json!({"id": id}), None);
        detail["finding"]["state"].clone()
    };

    let manifest = at(&ws, &format!("{ASSET}/chr_paper_crane.manifest.json"));
    let good = std::fs::read(&manifest).unwrap();
    write_file(&manifest, b"{ not json");
    assert_eq!(
        state_after_doctor("k-1"),
        "new",
        "the asset wasn't looked at"
    );

    write_file(&manifest, &good);
    move_dir(&ws, STRAY, "r_stray");
    assert_eq!(state_after_doctor("k-2"), "verified_fixed");
}

/// The trash fix asks first, its `will` naming the orphan; approved, the orphan is in the
/// workspace trash, and undoing the run restores it exactly.
#[test] // spec: CORE-038, QA-112
fn trash_asks_first_and_restores() {
    let env = TestEnv::new();
    let ws = served_workspace(&env, "trash");
    write_file(&at(&ws, &format!("{STRAY}/left.png")), b"left by a crash");
    let before = files_of(&ws);
    let _core = core(&env);
    let mut pipe = cli_pipe(&env, &ws);
    let mut app = TestApp::start(&env, Some(&ws), &[]);

    let finding = orphan_finding(&mut pipe).expect("a store.orphan finding");
    assert_eq!(finding["state"], "new", "{finding}");
    let asked = app.tool(
        "diagnostics.fix",
        json!({"finding": finding["id"], "fix": "orphan_trash"}),
        Some("k-trash"),
    );
    let id = asked["structured"]["pending_confirmation"]["confirmation_id"]
        .as_str()
        .unwrap_or_else(|| panic!("{asked}"))
        .to_string();
    assert_eq!(files_of(&ws), before, "nothing moves before you answer");
    let listed = pipe.call("app/confirmations.list", json!({"state": "pending"}));
    let pending = listed["result"]["confirmations"]
        .as_array()
        .unwrap()
        .clone();
    let row = pending.iter().find(|c| c["id"] == id.as_str()).unwrap();
    let will = row["arguments"]["will"]
        .as_str()
        .unwrap_or_else(|| panic!("{row}"));
    assert!(will.contains(STRAY), "{will}");
    // Plain words (Appendix M "Asking"): its label, then its own text naming the workspace by
    // its name and folder; no code name, no place and no finding id.
    let ws_name = ws.file_name().unwrap().to_string_lossy().into_owned();
    let text = will
        .strip_prefix("Move the orphan to the trash. It moves 1 orphan of the workspace \"")
        .unwrap_or_else(|| panic!("{will}"));
    assert!(
        text.contains("\" in the folder ") && text.contains(&ws_name),
        "{will}"
    );
    assert!(
        text.contains("to the workspace trash, from where it can be restored:"),
        "{will}"
    );
    assert!(!will.contains(finding["id"].as_str().unwrap()), "{will}");
    for raw in ["workspace:", "process:", "check:", "engine:", "volume:"] {
        assert!(!will.contains(raw), "{raw} in {will}");
    }
    for code in lil_protocol::codes::ALL {
        assert!(!will.contains(code.code), "{} in {will}", code.code);
    }

    let answered = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    let until = Instant::now() + DEADLINE;
    while at(&ws, STRAY).exists() {
        assert!(Instant::now() < until, "the approved trash didn't run");
        std::thread::sleep(Duration::from_millis(20));
    }
    let trash = pipe.tool_ok("trash.list", json!({"scope": "workspace"}), None);
    let entry = trash["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["reason"] == ORPHAN_TRASH_REASON)
        .unwrap_or_else(|| panic!("{trash}"))
        .clone();
    assert_eq!(entry["original_path"], STRAY, "{entry}");

    let run = wait_for_run(&mut pipe, &finding["id"], "orphan_trash");
    assert_eq!(run["result"], "done", "{run}");
    pipe.tool_ok(
        "diagnostics.undo",
        json!({"fix_run": run["id"]}),
        Some("k-u"),
    );
    assert_eq!(files_of(&ws), before, "the undo restores it exactly");
}

/// Nothing is removed for good: a put-back and its undo, and the trash and its restore, leave
/// every file as it was; a sealed version folder is never changed by either fix.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-038, CORE-110
async fn nothing_removed_for_good() {
    let ws = workspace("for-good");
    move_dir(&ws.root, RUN, MOVED);
    let before = files_of(&ws.root);
    let listed = ws.store.orphans().await.unwrap();
    let done = ws.store.put_back_orphan(&p(MOVED), &listed).await.unwrap();
    ws.store.undo_put_back(&done).await.unwrap();
    assert_eq!(files_of(&ws.root), before);

    let entry = ws
        .store
        .trash(&p(MOVED), ORPHAN_TRASH_REASON)
        .await
        .unwrap();
    assert!(!at(&ws.root, MOVED).exists());
    ws.store
        .trash_restore_to(&entry.entry_id, None, None, Writer::Other)
        .await
        .unwrap();
    assert_eq!(
        files_of(&ws.root),
        before,
        "the trash keeps everything it takes"
    );

    let sealed = format!("{ASSET}/v1.0.0");
    let why = ws
        .store
        .put_back_orphan(&p(&sealed), &[p(&sealed)])
        .await
        .unwrap_err();
    assert!(why.contains("sealed") && why.contains(&sealed), "{why}");
    let why = OrphanWork::refuses_trash(&sealed).expect("a sealed folder is refused");
    assert!(why.contains("sealed") && why.contains(&sealed), "{why}");
    let staging = ".lilith/staging/sh_00000000000000bb";
    assert_eq!(
        OrphanWork::refuses_trash(staging),
        None,
        "a staging leftover"
    );
    let legacy = format!("{LEGACY_WORKSPACE_DIR}/staging/sh_00000000000000bb");
    let why = OrphanWork::refuses_trash(&legacy).expect("the legacy data folder is refused");
    assert!(why.contains("stays listed"), "{why}");
    assert_eq!(files_of(&ws.root), before);
}

/// `orphan.put_back` puts back the one orphan it names, as a fix run of the workspace's
/// `store.orphan` finding; another orphan still listed after it brings the finding back.
#[test] // spec: CORE-038
fn the_put_back_tool_puts_back_one_named_orphan_and_records_a_run() {
    let env = TestEnv::new();
    let ws = served_workspace(&env, "tool-put-back");
    let _core = core(&env);
    let mut pipe = cli_pipe(&env, &ws);
    move_dir(&ws, RUN, MOVED);
    write_file(&at(&ws, &format!("{STRAY}/left.png")), b"left by a crash");

    let run = pipe.tool_ok("orphan.put_back", json!({"orphan": MOVED}), Some("k-pb"));
    assert_eq!(
        (run["fix"].as_str(), run["result"].as_str()),
        (Some("orphan_put_back"), Some("done")),
        "{run}"
    );
    assert_eq!(
        run["undo"]["put_back"].as_array().unwrap().len(),
        1,
        "{run}"
    );
    for file in FILES {
        assert!(at(&ws, &format!("{RUN}/{file}")).is_file(), "{file}");
    }
    assert!(
        at(&ws, &format!("{STRAY}/left.png")).is_file(),
        "only the named one"
    );
    let finding = orphan_finding(&mut pipe).expect("a store.orphan finding");
    assert_eq!(finding["id"], run["finding"], "{finding}");
    assert_eq!(finding["state"], "came_back", "{finding}");
    assert_eq!(
        finding["came_back_after"]["fix"], "orphan_put_back",
        "{finding}"
    );
    let detail = pipe.tool_ok("diagnostics.finding", json!({"id": finding["id"]}), None);
    let newest = newest_occurrence(&detail);
    // One orphan still listed, its path cut as the store cuts every `orphans` value (Appendix M
    // "App reports"); `workspace.doctor` names it.
    assert_eq!(newest["data"]["orphans"], json!(["<path>"]), "{detail}");

    let unknown = pipe.tool("orphan.put_back", json!({"orphan": RUN}), Some("k-x"));
    assert_eq!(unknown["error"]["code"], "params.invalid", "{unknown}");
}

/// `orphan.put_back` of a partial match fails and changes nothing; the run is kept `failed`.
#[test] // spec: CORE-038
fn the_put_back_tool_refuses_a_partial_match_and_changes_nothing() {
    let env = TestEnv::new();
    let ws = served_workspace(&env, "tool-partial");
    let _core = core(&env);
    let mut pipe = cli_pipe(&env, &ws);
    move_dir(&ws, RUN, MOVED);
    change_a_byte(&ws, &format!("{MOVED}/crane_c.png"));
    let before = files_of(&ws);

    let refused = pipe.tool("orphan.put_back", json!({"orphan": MOVED}), Some("k-pb"));
    assert_eq!(
        refused["error"]["code"], "diagnostics.fix_failed",
        "{refused}"
    );
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("stays listed"),
        "{refused}"
    );
    assert_eq!(files_of(&ws), before);
    let finding = orphan_finding(&mut pipe).expect("a store.orphan finding");
    let run = wait_for_run(&mut pipe, &finding["id"], "orphan_put_back");
    assert_eq!(run["result"], "failed", "{run}");
}

/// `orphan.trash` asks before it moves anything, every caller; approved, the retry moves the
/// orphan to the trash and answers its entry.
#[test] // spec: CORE-038, QA-112
fn the_trash_tool_asks_before_trashing() {
    let env = TestEnv::new();
    let ws = served_workspace(&env, "tool-trash");
    let _core = core(&env);
    let mut app = TestApp::start(&env, Some(&ws), &[]);
    write_file(&at(&ws, &format!("{STRAY}/left.png")), b"left by a crash");
    let before = files_of(&ws);

    let first = app.tool("orphan.trash", json!({"orphan": STRAY}), Some("k-t"));
    assert_eq!(first["status"], "pending_confirmation", "{first}");
    assert_eq!(files_of(&ws), before, "nothing moves before you answer");
    let id = first["confirmation_id"].as_str().unwrap().to_string();
    let answered = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    let done = app.tool("orphan.trash", json!({"orphan": STRAY}), Some("k-t"));
    assert_eq!(done["status"], "ok", "{done}");
    assert_eq!(done["structured"]["original_path"], STRAY, "{done}");
    assert_eq!(done["structured"]["reason"], ORPHAN_TRASH_REASON, "{done}");
    assert!(!at(&ws, STRAY).exists());
}

/// PDF-R19: what recovery put back is recorded first, then the orphans it left are reported, so
/// the finding comes back after the put-back's claim instead of waiting in `verifying`.
#[test] // spec: CORE-038
fn recovery_that_leaves_orphans_brings_the_finding_back() {
    let env = TestEnv::new();
    let ws = served_workspace(&env, "recovery-left");
    move_dir(&ws, RUN, MOVED);
    write_file(&at(&ws, &format!("{STRAY}/left.png")), b"left by a crash");
    let _core = core(&env);
    let mut pipe = cli_pipe(&env, &ws);

    assert!(!at(&ws, MOVED).exists(), "the matching orphan went back");
    let finding = orphan_finding(&mut pipe).expect("a store.orphan finding");
    assert_eq!(finding["state"], "came_back", "{finding}");
    assert_eq!(
        finding["came_back_after"]["fix"], "orphan_put_back",
        "{finding}"
    );
    let detail = pipe.tool_ok("diagnostics.finding", json!({"id": finding["id"]}), None);
    let run = &detail["fix_runs"][0];
    assert_eq!(
        (run["fix"].as_str(), run["result"].as_str()),
        (Some("orphan_put_back"), Some("done")),
        "{detail}"
    );
    let newest = newest_occurrence(&detail);
    // One orphan still listed, its path cut as the store cuts every `orphans` value (Appendix M
    // "App reports"); `workspace.doctor` names it.
    assert_eq!(newest["data"]["orphans"], json!(["<path>"]), "{detail}");
}

/// Undo is all or nothing: a put-back whose file changed, or whose old place is taken, is
/// refused, and in a run of several put-backs one refusal moves none of them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-038
async fn undo_refuses_when_a_file_changed_or_its_place_is_taken() {
    let ws = workspace("undo-refused");
    move_dir(&ws.root, RUN, MOVED);
    let listed = ws.store.orphans().await.unwrap();
    let done = ws.store.put_back_orphan(&p(MOVED), &listed).await.unwrap();

    // A file changed since it was put back.
    change_a_byte(&ws.root, &format!("{RUN}/crane_c.png"));
    let before = files_of(&ws.root);
    let why = ws.store.undo_put_back(&done).await.unwrap_err();
    assert!(
        why.contains("changed") && why.contains("nothing was moved"),
        "{why}"
    );
    assert_eq!(files_of(&ws.root), before, "a changed file: nothing moved");
    change_a_byte(&ws.root, &format!("{RUN}/crane_c.png"));

    // Its old place is taken now.
    write_file(
        &at(&ws.root, &format!("{MOVED}/crane_c_cutout.png")),
        b"someone else's file",
    );
    let before = files_of(&ws.root);
    let why = ws.store.undo_put_back(&done).await.unwrap_err();
    assert!(
        why.contains("never overwritten") && why.contains("nothing was moved"),
        "{why}"
    );
    assert_eq!(files_of(&ws.root), before, "a taken place: nothing moved");
    move_dir(&ws.root, MOVED, &format!("{ASSET}/candidates/r_taken"));

    // Two put-backs undone as one: the second refuses, so the first doesn't move either.
    let (a, b) = (
        format!("{ASSET}/candidates/r_a"),
        format!("{ASSET}/candidates/r_b"),
    );
    fsops::ensure_dir(&at(&ws.root, &a)).unwrap();
    fsops::ensure_dir(&at(&ws.root, &b)).unwrap();
    move_dir(
        &ws.root,
        &format!("{RUN}/crane_c.png"),
        &format!("{a}/crane_c.png"),
    );
    move_dir(
        &ws.root,
        &format!("{RUN}/crane_c_cutout.png"),
        &format!("{b}/crane_c_cutout.png"),
    );
    let listed = ws.store.orphans().await.unwrap();
    let first = ws.store.put_back_orphan(&p(&a), &listed).await.unwrap();
    let second = ws.store.put_back_orphan(&p(&b), &listed).await.unwrap();
    change_a_byte(&ws.root, &format!("{RUN}/crane_c_cutout.png"));
    let before = files_of(&ws.root);
    let why = ws
        .store
        .undo_put_backs(&[first.clone(), second.clone()])
        .await
        .unwrap_err();
    assert!(why.contains("nothing was moved"), "{why}");
    assert_eq!(
        files_of(&ws.root),
        before,
        "one refusal: neither put-back moved"
    );
    change_a_byte(&ws.root, &format!("{RUN}/crane_c_cutout.png"));
    ws.store.undo_put_backs(&[first, second]).await.unwrap();
    assert!(at(&ws.root, &format!("{a}/crane_c.png")).is_file());
    assert!(at(&ws.root, &format!("{b}/crane_c_cutout.png")).is_file());
}

/// The trash fix's undo is all or nothing too: when one entry's old place is taken, no entry
/// is restored.
#[test] // spec: CORE-038
#[allow(clippy::disallowed_methods)] // the test arranges its own files
fn the_trash_undo_restores_nothing_when_one_place_is_taken() {
    let env = TestEnv::new();
    let ws = served_workspace(&env, "trash-undo");
    let other = format!("{ASSET}/candidates/r_stray_two");
    write_file(&at(&ws, &format!("{STRAY}/left.png")), b"left by a crash");
    write_file(&at(&ws, &format!("{other}/left.png")), b"also left");
    let _core = core(&env);
    let mut pipe = cli_pipe(&env, &ws);
    let mut app = TestApp::start(&env, Some(&ws), &[]);

    let finding = orphan_finding(&mut pipe).expect("a store.orphan finding");
    let asked = app.tool(
        "diagnostics.fix",
        json!({"finding": finding["id"], "fix": "orphan_trash"}),
        Some("k-trash"),
    );
    let id = asked["structured"]["pending_confirmation"]["confirmation_id"]
        .as_str()
        .unwrap_or_else(|| panic!("{asked}"))
        .to_string();
    let answered = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    let run = wait_for_run(&mut pipe, &finding["id"], "orphan_trash");
    assert_eq!(run["result"], "done", "{run}");
    assert_eq!(run["undo"]["trashed"].as_array().unwrap().len(), 2, "{run}");
    assert!(!at(&ws, STRAY).exists() && !at(&ws, &other).exists());

    write_file(&at(&ws, &format!("{other}/new.png")), b"made since");
    let before = files_of(&ws);
    let refused = pipe.tool(
        "diagnostics.undo",
        json!({"fix_run": run["id"]}),
        Some("k-u"),
    );
    assert_eq!(
        refused["error"]["code"], "diagnostics.fix_failed",
        "{refused}"
    );
    let message = refused["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("never overwritten") && message.contains("nothing was restored"),
        "{refused}"
    );
    assert_eq!(files_of(&ws), before, "nothing was restored");
    assert!(
        !at(&ws, STRAY).exists(),
        "the free one stays in the trash too"
    );

    // Nor when one's folder is reached through a link now.
    let candidates = at(&ws, &format!("{ASSET}/candidates"));
    let outside = env.root().join("outside");
    std::fs::rename(&candidates, &outside).unwrap();
    std::fs::remove_dir_all(outside.join("r_stray_two")).unwrap();
    lil_platform::fs::create_junction(&candidates, &outside).unwrap();
    let before = files_of(&outside);
    let refused = pipe.tool(
        "diagnostics.undo",
        json!({"fix_run": run["id"]}),
        Some("k-u2"),
    );
    let message = refused["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("nothing was restored") && message.contains("link or junction"),
        "{refused}"
    );
    assert_eq!(files_of(&outside), before);
}

/// A staging leftover no live handle holds goes to the trash and comes back to exactly its old
/// staging path, never over anything; a live handle's entry is refused, and `Store::trash`
/// still refuses the data folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-038
async fn a_staging_leftover_is_trashed_and_restored_exactly() {
    let ws = workspace("staging");
    let seal = ".lilith/staging/seal-sh_00000000000000aa";
    let file = format!("{seal}/crane_c.png");
    write_file(&at(&ws.root, &file), b"a half-sealed copy");
    assert!(ws.store.orphans().await.unwrap().contains(&p(seal)));
    let refused = ws.store.trash(&p(seal), ORPHAN_TRASH_REASON).await;
    assert!(
        matches!(refused, Err(StoreError::PathInvalid { .. })),
        "{refused:?}"
    );

    let entry = ws.store.trash_staging_orphan(&p(seal)).await.unwrap();
    assert_eq!(
        (entry.reason.as_str(), entry.original_path.as_str()),
        (ORPHAN_TRASH_REASON, seal)
    );
    assert!(!at(&ws.root, seal).exists());
    let back = ws
        .store
        .trash_restore_to(&entry.entry_id, None, None, Writer::Other)
        .await
        .unwrap();
    assert_eq!(back, p(seal));
    assert_eq!(
        std::fs::read(at(&ws.root, &file)).unwrap(),
        b"a half-sealed copy"
    );

    // Restored only where its place is free.
    let entry = ws.store.trash_staging_orphan(&p(seal)).await.unwrap();
    write_file(
        &at(&ws.root, &format!("{seal}/other.png")),
        b"someone else's",
    );
    let taken = ws
        .store
        .trash_restore_to(&entry.entry_id, None, None, Writer::Other)
        .await;
    assert!(
        matches!(taken, Err(StoreError::RestoreConflict(_))),
        "{taken:?}"
    );
    assert!(ws.store.trash_entry(&entry.entry_id).await.is_ok());
    assert_eq!(
        std::fs::read(at(&ws.root, &format!("{seal}/other.png"))).unwrap(),
        b"someone else's"
    );
    // Nor under another name.
    let renamed = ws
        .store
        .trash_restore_to(&entry.entry_id, Some("seal-elsewhere"), None, Writer::Other)
        .await;
    assert!(renamed.is_err(), "{renamed:?}");

    // A live handle's entry, and its sealing folder, stay.
    let handle = ws.store.staging_handle().await.unwrap();
    write_file(&handle.dir.join("crane_c.png"), b"being staged");
    for name in [handle.id.clone(), format!("seal-{}", handle.id)] {
        let rel = p(&format!(".lilith/staging/{name}"));
        let refused = ws.store.trash_staging_orphan(&rel).await;
        assert!(
            matches!(&refused, Err(StoreError::PathInvalid { why, .. }) if why.contains("live")),
            "{name}: {refused:?}"
        );
    }
    assert!(handle.dir.join("crane_c.png").is_file());
}

/// The real probe, except that `long_name` expands the staging name `alias` to `long`, as
/// Windows does for an 8.3 short name, or fails for every path.
#[derive(Debug)]
struct AliasProbe {
    alias: String,
    long: String,
    fail: bool,
}

impl AliasProbe {
    /// `path` with its last component `alias` read as `long`.
    fn unalias(&self, path: &Path) -> PathBuf {
        match path.file_name() {
            Some(n) if n.to_string_lossy().eq_ignore_ascii_case(&self.alias) => {
                path.with_file_name(&self.long)
            }
            _ => path.to_path_buf(),
        }
    }
}

impl Probe for AliasProbe {
    fn identity(&self, path: &Path) -> io::Result<FileIdentity> {
        SystemProbe.identity(&self.unalias(path))
    }

    fn volume_info(&self, path: &Path) -> io::Result<VolumeInfo> {
        SystemProbe.volume_info(path)
    }

    fn open_read(&self, path: &Path) -> io::Result<std::fs::File> {
        SystemProbe.open_read(path)
    }

    fn long_name(&self, path: &Path) -> io::Result<PathBuf> {
        if self.fail {
            return Err(io::Error::other("the long-name lookup failed"));
        }
        SystemProbe.long_name(&self.unalias(path))
    }
}

/// A live handle is found by its long name: an 8.3 alias of it is refused for the trash and
/// for a restore, and a name whose long form can't be read is refused (fail closed). The
/// resolver is a stub, so this runs on every volume; the volume's own short name is tried too
/// where it makes one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-038
async fn a_live_handle_is_found_by_its_long_name() {
    let alias = "SH_000~1";
    let ws = workspace_with("alias", |_| {
        Arc::new(AliasProbe {
            alias: alias.to_string(),
            long: "sh_0000000000000001".to_string(),
            fail: false,
        })
    });
    let handle = ws.store.staging_handle().await.unwrap();
    assert_eq!(handle.id, "sh_0000000000000001", "the stub's long name");
    write_file(&handle.dir.join("crane_c.png"), b"being staged");
    let short = p(&format!(".lilith/staging/{alias}"));
    let refused = ws.store.trash_staging_orphan(&short).await;
    assert!(
        matches!(&refused, Err(StoreError::PathInvalid { why, .. }) if why.contains("live")),
        "{refused:?}"
    );
    assert!(handle.dir.join("crane_c.png").is_file());

    // A restore to an entry whose long name is live is refused too: an orphan trashed under
    // the alias's name comes back only while no live handle holds that name.
    let stray = ".lilith/staging/SH_000~1";
    let other = workspace("alias-restore");
    write_file(
        &at(&other.root, &format!("{stray}/x.png")),
        b"left by a crash",
    );
    let entry = other.store.trash_staging_orphan(&p(stray)).await.unwrap();
    let probed = Store::new(
        other.root.clone(),
        other.state.clone(),
        FailPoints::none(),
        FakeClock::new(),
        Arc::new(SeqIds::new()),
        Arc::new(AliasProbe {
            alias: alias.to_string(),
            long: "sh_0000000000000001".to_string(),
            fail: false,
        }),
    );
    let live = probed.staging_handle().await.unwrap();
    assert_eq!(live.id, "sh_0000000000000001");
    let refused = probed
        .trash_restore_to(&entry.entry_id, None, None, Writer::Other)
        .await;
    assert!(
        matches!(&refused, Err(StoreError::PathInvalid { why, .. }) if why.contains("live")),
        "{refused:?}"
    );
    assert!(probed.trash_entry(&entry.entry_id).await.is_ok());

    // A long form that can't be read refuses.
    let failing = workspace_with("alias-fail", |_| {
        Arc::new(AliasProbe {
            alias: alias.to_string(),
            long: "sh_0000000000000001".to_string(),
            fail: true,
        })
    });
    let seal = ".lilith/staging/seal-sh_00000000000000aa";
    write_file(&at(&failing.root, &format!("{seal}/x.png")), b"x");
    let refused = failing.store.trash_staging_orphan(&p(seal)).await;
    assert!(
        matches!(&refused, Err(StoreError::PathInvalid { why, .. }) if why.contains("long form")),
        "{refused:?}"
    );
    assert!(at(&failing.root, seal).is_dir());

    // The volume's own 8.3 name, where it makes one.
    let real = workspace("alias-real");
    let handle = real.store.staging_handle().await.unwrap();
    write_file(&handle.dir.join("crane_c.png"), b"being staged");
    let short = lil_platform::fs::short_name(&handle.dir).unwrap();
    if short.file_name() == handle.dir.file_name() {
        println!("8.3 names are off on this volume: the stub alone tested the resolver");
    } else {
        let name = short.file_name().unwrap().to_string_lossy().into_owned();
        let refused = real
            .store
            .trash_staging_orphan(&p(&format!(".lilith/staging/{name}")))
            .await;
        assert!(
            matches!(&refused, Err(StoreError::PathInvalid { why, .. }) if why.contains("live")),
            "{name}: {refused:?}"
        );
        assert!(handle.dir.join("crane_c.png").is_file());
    }
}

/// A failure of the orphan scan is reported, not only logged: a folder it can't list
/// (`core.upkeep_failed`), an asset folder it can't list (`core.upkeep_failed`), and a
/// manifest that doesn't parse or can't be read (`manifest.needs_repair`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-038, QA-122
async fn the_orphan_scans_failures_are_reported() {
    let ws = workspace_with("scan-unlisted", |root| {
        Arc::new(Unlistable(at(root, "notes/hidden")))
    });
    write_file(&at(&ws.root, "notes/hidden/a.txt"), b"x");
    ws.store.orphans().await.unwrap();
    let folders = ws
        .reports
        .of("core.upkeep_failed", "orphan scan couldn't list");
    assert_eq!(folders, [json!({"folders": ["notes/hidden"]})]);

    let ws = workspace_with("scan-asset", |root| Arc::new(Unlistable(at(root, ASSET))));
    ws.store.orphans().await.unwrap();
    let asset = ws
        .reports
        .of("core.upkeep_failed", "asset folder can't be listed");
    assert_eq!(asset, [json!({"folder": ASSET})]);

    let ws = workspace("scan-manifest");
    let manifest = format!("{ASSET}/chr_paper_crane.manifest.json");
    write_file(&at(&ws.root, &manifest), b"{ not json");
    ws.store.orphans().await.unwrap();
    let parsed = ws.reports.of("manifest.needs_repair", "doesn't parse");
    assert_eq!(parsed, [json!({"manifest": manifest})]);

    // A manifest that is a folder can't be read.
    move_dir(
        &ws.root,
        &manifest,
        &format!("{ASSET}/candidates/kept.json"),
    );
    write_file(&at(&ws.root, &format!("{manifest}/inside.txt")), b"x");
    ws.store.orphans().await.unwrap();
    let unread = ws.reports.of("manifest.needs_repair", "can't be read");
    assert_eq!(unread, [json!({"manifest": manifest})]);
}

/// A step of recovery that fails is reported as `core.upkeep_failed` and left for the next
/// open: a folder it can't list, a stale temp file or a backup it can't resolve, a pending row
/// it can't resolve, and orphans it can't list.
#[tokio::test(start_paused = true)] // spec: ARCH-074, QA-122
async fn recoverys_failures_are_reported() {
    let ws = workspace_with("recover-unlisted", |root| {
        Arc::new(Unlistable(at(root, "notes/hidden")))
    });
    write_file(&at(&ws.root, "notes/hidden/a.txt"), b"x");
    let report = ws.store.recover().await.unwrap();
    assert_eq!(report.unlisted, [p("notes/hidden")]);
    let unlisted = ws
        .reports
        .of("core.upkeep_failed", "Recovery couldn't list");
    assert_eq!(unlisted, [json!({"folders": ["notes/hidden"]})]);

    // A stale temp file and a backup with no row, each held with no sharing.
    let ws = workspace("recover-held");
    let (dead, _child) = exited_pid();
    let temp = format!("notes/.a.txt.lil-tmp-{dead}-1");
    let backup = format!("notes/.b.txt.lil-bak-{dead}-1");
    write_file(&at(&ws.root, &temp), b"half");
    write_file(&at(&ws.root, &backup), b"old");
    write_file(&at(&ws.root, "notes/b.txt"), b"new");
    let held = [
        HandleHolder::hold(&at(&ws.root, &temp), Share::None),
        HandleHolder::hold(&at(&ws.root, &backup), Share::None),
    ];
    ws.store.recover().await.unwrap();
    drop(held);
    let temps = ws.reports.of("core.upkeep_failed", "stale temporary file");
    assert_eq!(temps, [json!({"path": temp})]);
    let backups = ws
        .reports
        .of("core.upkeep_failed", "backup left by a stopped write");
    assert_eq!(backups, [json!({"path": "notes/b.txt"})]);
    assert!(at(&ws.root, &temp).is_file() && at(&ws.root, &backup).is_file());

    // A pending row whose folder is a file now.
    let ws = workspace("recover-row");
    write_file(&at(&ws.root, "notes"), b"a file where a folder was");
    ws.state
        .set_pending(&Pending {
            path: "notes/a.txt".to_string(),
            old_sha256: None,
            new_sha256: sha256_bytes(b"v1"),
            started_utc: 0,
        })
        .await
        .unwrap();
    ws.store.recover().await.unwrap();
    let rows = ws
        .reports
        .of("core.upkeep_failed", "couldn't be resolved; it stays");
    assert_eq!(rows, [json!({"path": "notes/a.txt"})]);
    assert!(ws.state.pending("notes/a.txt").await.unwrap().is_some());

    // The orphans can't be listed: `projects` is a file.
    let ws = workspace("recover-orphans");
    move_dir(&ws.root, "projects", "projects-moved");
    write_file(&at(&ws.root, "projects"), b"not a folder");
    let report = ws.store.recover().await.unwrap();
    assert!(report.put_back.is_empty());
    let orphans = ws
        .reports
        .of("core.upkeep_failed", "orphans couldn't be listed");
    assert_eq!(orphans, [Value::Null]);
}

/// A workspace open whose recovery stops, and whose orphans can't be listed, reports both as
/// `core.upkeep_failed` at the workspace's place, and still opens.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-038, QA-122
async fn an_open_reports_a_recovery_that_stopped() {
    let env = TestEnv::new();
    let ws = std::fs::canonicalize(env.copy_fixture_workspace("open-unlisted")).unwrap();
    let text = ws.to_string_lossy().into_owned();
    let ws = PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text));
    let clock: Arc<dyn Clock> = FakeClock::new();
    let bus = Arc::new(EventBus::new(clock.clone()));
    let reports = Arc::new(Reports::default());
    bus.set_reporter(&(reports.clone() as Arc<dyn Reporter>));
    let hub = WorkspaceHub::new(
        env.env.clone(),
        Arc::new(StateRegistry::open(&env.env, no_fatal()).unwrap()),
        bus.clone(),
        clock,
        Arc::new(SeqIds::new()),
        FailPoints::none(),
        Arc::new(Unlistable(ws.clone())),
        lil_core::watch::WatchConfig::default(),
    );
    let reference = WorkspaceRef {
        id: Env::workspace_hash(&ws),
        path: ws.clone(),
    };
    tokio::time::timeout(DEADLINE, hub.open(&reference))
        .await
        .expect("the open")
        .expect("the open");
    assert_eq!(
        reports.of("core.upkeep_failed", "recovery stopped").len(),
        1
    );
    assert_eq!(
        reports
            .of("core.upkeep_failed", "orphans can't be listed")
            .len(),
        1
    );
}

/// One tool call lists the workspace's orphans once before its work and once after it, so a
/// scan failure (here a manifest that doesn't parse) adds two occurrences per call, not one
/// per step.
#[test] // spec: CORE-038, QA-106
fn one_tool_call_lists_the_orphans_once_before_and_once_after() {
    let env = TestEnv::new();
    let ws = served_workspace(&env, "tool-scans");
    write_file(
        &at(
            &ws,
            "projects/sketchbook/assets/broken/broken.manifest.json",
        ),
        b"{ not json",
    );
    let _core = core(&env);
    let mut pipe = cli_pipe(&env, &ws);
    move_dir(&ws, RUN, MOVED);
    write_file(&at(&ws, &format!("{STRAY}/left.png")), b"left by a crash");

    let scans = |pipe: &mut RawPipe| {
        let listed = pipe.tool_ok("diagnostics.findings", json!({}), None);
        listed["findings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["code"] == "manifest.needs_repair")
            .map_or(0, |f| f["occurrences"].as_u64().unwrap())
    };
    let before = scans(&mut pipe);
    let run = pipe.tool_ok("orphan.put_back", json!({"orphan": MOVED}), Some("k-pb"));
    assert_eq!(run["result"], "done", "{run}");
    assert_eq!(
        scans(&mut pipe) - before,
        2,
        "one listing before the work, one after"
    );
}

/// The id of a process that has exited (the test binary, asked to run no test).
fn exited_pid() -> (u32, std::process::Child) {
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "no_such_test_runs_here", "--quiet"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("start the test binary");
    child.wait().expect("wait for it");
    (child.id(), child)
}

// ---------------------------------------------------------------------------------------------
// An in-process core.
// ---------------------------------------------------------------------------------------------

/// An in-process core on `env` that trusts the test app.
fn core(env: &TestEnv) -> lil_core::CoreThread {
    core_with(env, &Arc::new(SeqIds::new()))
}

/// [`core`], taking its ids from `ids`: a second core on `env` makes none again.
fn core_with(env: &TestEnv, ids: &Arc<SeqIds>) -> lil_core::CoreThread {
    let base = CoreConfig::for_env(env.env.clone()).expect("core config");
    start_in_thread(CoreConfig {
        clock: FakeClock::new(),
        ids: ids.clone(),
        test_parent_pid: None,
        failpoints: FailPoints::none(),
        trusted: TrustedDirs {
            app_dirs: vec![ensure_built().dir.clone()],
            test_app: true,
            ..base.trusted.clone()
        },
        ..base
    })
}

/// A copy of the fixture workspace registered as `env`'s default.
fn served_workspace(env: &TestEnv, name: &str) -> PathBuf {
    let ws = env.copy_fixture_workspace(name);
    env.register_workspace(&ws, true);
    ws
}

/// A `cli` connection whose hello names `ws`, once the core has opened `ws` (a workspace tool
/// opens it, and its recovery runs then).
fn cli_pipe(env: &TestEnv, ws: &Path) -> RawPipe {
    let mut pipe = RawPipe::connect(env);
    let hello = pipe.hello(json!({"workspace": env.workspace_id(ws)}));
    assert_eq!(hello["result"]["status"], "ok", "{hello}");
    pipe.tool_ok("trash.list", json!({"scope": "workspace"}), None);
    pipe
}

/// The open `store.orphan` finding, if any.
fn orphan_finding(pipe: &mut RawPipe) -> Option<Value> {
    let listed = pipe.tool_ok("diagnostics.findings", json!({}), None);
    listed["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "store.orphan")
        .cloned()
}

/// The newest occurrence of a `diagnostics.finding` answer.
fn newest_occurrence(detail: &Value) -> &Value {
    detail["occurrences"]
        .as_array()
        .and_then(|o| o.iter().max_by_key(|o| o["seq"].as_u64()))
        .unwrap_or_else(|| panic!("{detail}"))
}

/// The newest run of `fix` of finding `id`, waited for.
fn wait_for_run(pipe: &mut RawPipe, id: &Value, fix: &str) -> Value {
    let until = Instant::now() + DEADLINE;
    loop {
        let detail = pipe.tool_ok("diagnostics.finding", json!({"id": id}), None);
        let runs = detail["fix_runs"].as_array().cloned().unwrap_or_default();
        if let Some(run) = runs.iter().rev().find(|r| r["fix"] == fix) {
            return run.clone();
        }
        assert!(Instant::now() < until, "no {fix} run: {detail}");
        std::thread::sleep(Duration::from_millis(20));
    }
}
