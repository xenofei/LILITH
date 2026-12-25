//! Phase 1 of a backup run, the stage, and its overlay (OPS-071, OPS-072, OPS-074, OPS-075,
//! OPS-087, ARCH-084; Appendix L "The stage folder and the two phases"), against temporary
//! folders and test state databases (OPS-090).
//!
//! The core's write gate is one per process, so these tests take turns ([`serial`]).
//! Wall-clock durations here are failure deadlines or short waits that only give a blocked
//! writer the chance to run (it must not), never measurements (QA-031).

use std::collections::BTreeSet;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use lil_core::backup::stage::{
    self, ItemKind, StageCtx, StageError, StageMap, Staged, Tokens, Within,
};
use lil_core::state::{StateDb, StateScope};
use lil_core::store::{Expect, FailPoints, Store, Writer, WsPath, append_loose_usage, fsops};
use lil_core::write_gate::{self, DRAIN_WITHIN};
use lil_platform::SystemClock;
use lil_platform::fs::SystemProbe;
use lil_testkit::files::write_file;
use lil_testkit::owner_words::assert_owner_words;
use lil_testkit::{FakeClock, SeqIds, TestEnv, sha256_file};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Map, Value, json};

/// A failure deadline only, never a measurement (QA-031).
const DEADLINE: Duration = Duration::from_secs(30);

fn serial() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Waits, polling, until `f` holds: a barrier, with [`DEADLINE`] only as the failure bound.
async fn until(what: &str, f: impl Fn() -> bool) {
    tokio::time::timeout(DEADLINE, async {
        while !f() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .expect("a tokio runtime")
}

fn no_fatal() -> Arc<dyn Fn(&str) + Send + Sync> {
    Arc::new(|what: &str| panic!("unexpected fatal report: {what}"))
}

type LogEvent = (String, Vec<(String, String)>);

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<LogEvent>>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Captured {
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        #[derive(Default)]
        struct Fields(String, Vec<(String, String)>);
        impl tracing::field::Visit for Fields {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                if field.name() == "message" {
                    self.0 = format!("{value:?}");
                } else {
                    self.1
                        .push((field.name().to_string(), format!("{value:?}")));
                }
            }
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        self.0.lock().unwrap().push((fields.0, fields.1));
    }
}

/// The binary's one subscriber, installed by the first test that asks.
fn captured() -> &'static Captured {
    static CAPTURED: OnceLock<Captured> = OnceLock::new();
    CAPTURED.get_or_init(|| {
        use tracing_subscriber::layer::SubscriberExt as _;
        let captured = Captured::default();
        tracing::subscriber::set_global_default(
            tracing_subscriber::registry().with(captured.clone()),
        )
        .expect("the only global subscriber of this test binary");
        captured
    })
}

/// A workspace with its local data and both databases, filled with one file of each kind
/// OPS-071 and OPS-072 name.
struct Fixture {
    // The databases close before the temporary folder goes (fields drop in order).
    suite_db: Arc<StateDb>,
    ws_db: Arc<StateDb>,
    ws: PathBuf,
    ws_local: PathBuf,
    env: TestEnv,
}

impl Fixture {
    fn new() -> Fixture {
        let env = TestEnv::new();
        let ws = env.make_workspace("w");
        let ws_local = env.env.workspace_local_dir(&ws).unwrap();
        let suite_db = Arc::new(
            StateDb::open(&env.env.suite_state_db(), StateScope::Suite, no_fatal()).unwrap(),
        );
        let ws_db = Arc::new(
            StateDb::open(
                &ws_local.join("state.db"),
                StateScope::Workspace,
                no_fatal(),
            )
            .unwrap(),
        );
        let f = Fixture {
            env,
            ws,
            ws_local,
            suite_db,
            ws_db,
        };
        f.fill();
        f
    }

    fn local(&self) -> PathBuf {
        self.env.env.local_dir()
    }

    fn fill(&self) {
        let (ws, local, wsl) = (&self.ws, self.local(), &self.ws_local);
        // OPS-071, staged.
        for rel in [
            "registry/redirects.yaml",
            "registry/usage.m1.2026-12.jsonl",
            "queue/jobs.m1.2026-12.jsonl",
            "projects/p/project.yaml",
            "projects/p/progress.md",
            "projects/p/assets/a/a.manifest.json",
        ] {
            write_file(&ws.join(rel), format!("{rel}\n").as_bytes());
        }
        write_file(&local.join("usage-loose.jsonl"), b"{\"seq\":1}\n");
        write_file(&wsl.join("picks.jsonl"), b"{\"decision\":\"pick\"}\n");
        // OPS-071, live: large folders that must not be copied.
        write_file(
            &wsl.join("snapshots").join("chunks").join("c.chunk"),
            &vec![7u8; 4 * 1024 * 1024],
        );
        write_file(&wsl.join("assistant").join("conv.jsonl"), b"{}\n");
        write_file(&wsl.join("picks").join("thumbs").join("x.png"), b"png");
        // Workspace files that are backed up live, not staged.
        write_file(
            &ws.join("projects/p/assets/a/candidates/r1/out.png"),
            b"image",
        );
        // OPS-072 and the other local files: never in the map.
        for path in [
            wsl.join("index.db"),
            wsl.join("thumbs").join("t.png"),
            local.join("telemetry.db"),
            local.join("diagnostics.db"),
            local.join("logs").join("core.2026-12-19.log"),
            local.join("pre-migration").join("x").join("suite-state.db"),
            local.join("claude-profiles").join("p1").join("creds.json"),
            local.join("recovery").join("lil-image").join("doc.json"),
            local.join("dev-notes").join("n.md"),
        ] {
            write_file(&path, b"not backed up");
        }
    }

    fn ctx(&self) -> StageCtx {
        StageCtx {
            env: self.env.env.clone(),
            workspace: self.ws.clone(),
            workspace_local: self.ws_local.clone(),
            suite_db: self.suite_db.clone(),
            workspace_db: self.ws_db.clone(),
            clock: Arc::new(SystemClock::new()),
            drain_within: DRAIN_WITHIN,
            while_paused: None,
            log_locked: None,
        }
    }

    fn stage_folder(&self) -> PathBuf {
        stage::folder(&self.env.env)
    }
}

fn read_only(path: &Path) -> Connection {
    Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .unwrap()
}

fn has_key(db: &Path, key: &str) -> bool {
    read_only(db)
        .query_row(
            "SELECT COUNT(*) FROM idempotency WHERE key = ?1",
            [key],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
        == 1
}

fn quick_check(db: &Path) -> String {
    read_only(db)
        .query_row("PRAGMA quick_check", [], |r| r.get(0))
        .unwrap()
}

fn usage_record(n: u64) -> Map<String, Value> {
    json!({ "n": n }).as_object().unwrap().clone()
}

/// Every file under `dir`, relative and `/`-separated.
fn files_under(dir: &Path) -> BTreeSet<String> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeSet<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path.strip_prefix(root).unwrap().to_string_lossy();
                out.insert(rel.replace('\\', "/"));
            }
        }
    }
    let mut out = BTreeSet::new();
    walk(dir, dir, &mut out);
    out
}

fn restores(map: &StageMap) -> BTreeSet<String> {
    map.items.iter().map(|i| i.restores_to.clone()).collect()
}

/// Every OPS-071 item the suite has a folder for so far is in the map. The local proposals
/// storage has none yet: the plan that makes that folder adds its live entry (Appendix L).
#[test] // spec: OPS-071, OPS-072, OPS-074
fn every_ops_071_item_that_has_a_folder_yet_is_in_the_map_and_nothing_of_ops_072_is() {
    let _one = serial();
    let f = Fixture::new();
    let Staged {
        folder,
        map,
        paused_ms: _,
    } = runtime().block_on(stage::make(f.ctx())).unwrap();
    assert_eq!(folder, f.stage_folder());
    assert_eq!(map.version, 1);
    assert!(map.made.ends_with('Z'), "{}", map.made);
    let staged: BTreeSet<String> = [
        "<workspace>/lilith.yaml",
        "<workspace>/registry/redirects.yaml",
        "<workspace>/registry/usage.m1.2026-12.jsonl",
        "<workspace>/queue/jobs.m1.2026-12.jsonl",
        "<workspace>/projects/p/project.yaml",
        "<workspace>/projects/p/progress.md",
        "<workspace>/projects/p/assets/a/a.manifest.json",
        "<local>/state.db",
        "<local>/usage-loose.jsonl",
        "<workspace-local>/state.db",
        "<workspace-local>/picks.jsonl",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let live: BTreeSet<String> = [
        "<workspace-local>/snapshots",
        "<workspace-local>/assistant",
        "<workspace-local>/picks",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    assert_eq!(
        restores(&map),
        staged.union(&live).cloned().collect(),
        "{map:#?}"
    );
    for item in &map.items {
        assert!(item.restores_to.starts_with('<'), "{item:?}");
        if live.contains(&item.restores_to) {
            assert_eq!(item.live.as_deref(), Some(item.restores_to.as_str()));
            assert_eq!((item.staged.as_ref(), &item.sha256), (None, &None));
            assert_eq!(item.kind, ItemKind::Folder);
        } else {
            let at = folder.join(item.staged.as_deref().unwrap());
            assert_eq!(item.live, None);
            assert_eq!(item.sha256.as_deref(), Some(sha256_file(&at).as_str()));
            let sqlite = item.restores_to.ends_with("/state.db");
            assert_eq!(
                item.kind,
                if sqlite {
                    ItemKind::Sqlite
                } else {
                    ItemKind::File
                }
            );
            if sqlite {
                assert_eq!(quick_check(&at), "ok");
            }
        }
    }
    // Nothing of OPS-072 (and no other local file), in the map or in the stage.
    let text = serde_json::to_string(&map.items).unwrap();
    for never in [
        "index.db",
        "telemetry.db",
        "diagnostics.db",
        "thumbs",
        "logs",
        "pre-migration",
        "claude-profiles",
        "recovery",
        "dev-notes",
        "candidates",
    ] {
        assert!(!text.contains(never), "{never} is in the map: {text}");
    }
    // Only the small set was copied: no live folder, no large file.
    let mut want: BTreeSet<String> = map.items.iter().filter_map(|i| i.staged.clone()).collect();
    want.insert("stage-map.json".to_string());
    assert_eq!(files_under(&folder), want);
    let written: StageMap =
        serde_json::from_slice(&std::fs::read(folder.join("stage-map.json")).unwrap()).unwrap();
    assert_eq!(written, map);
    assert_eq!(
        map.roots.keys().cloned().collect::<Vec<_>>(),
        ["<data>", "<local>", "<workspace-local>", "<workspace>"]
    );
    assert_eq!(map.roots["<workspace>"], f.ws.display().to_string());
}

/// Writers that start while the writes are paused (a store append and both databases') wait,
/// and finish after: the staged databases pass `quick_check` and agree, with the row written
/// before the pause in both and the one written during it in neither. Seen waiting, not
/// timed: the append waits on the gate, and each database's write in its parked actor's queue.
#[test] // spec: OPS-074, ARCH-084
fn writers_that_start_during_the_pause_wait_and_the_copies_agree() {
    let _one = serial();
    let f = Fixture::new();
    let rt = runtime();
    rt.block_on(async {
        for db in [&f.suite_db, &f.ws_db] {
            db.idem_begin("cli|none", "before", "h", 1).await.unwrap();
        }
        let writers: Arc<Mutex<Vec<tokio::task::JoinHandle<()>>>> = Arc::default();
        let finished = Arc::new(AtomicBool::new(false));
        let mut ctx = f.ctx();
        let (suite, ws, env) = (f.suite_db.clone(), f.ws_db.clone(), f.env.env.clone());
        ctx.while_paused = Some(Box::new({
            let (writers, finished) = (writers.clone(), finished.clone());
            move || {
                Box::pin(async move {
                    let mut started = Vec::new();
                    let dbs = [suite.clone(), ws.clone()];
                    for db in [suite, ws] {
                        let finished = finished.clone();
                        started.push(tokio::spawn(async move {
                            db.idem_begin("cli|none", "after", "h", 2).await.unwrap();
                            finished.store(true, Ordering::SeqCst);
                        }));
                    }
                    let done = finished.clone();
                    started.push(tokio::spawn(async move {
                        append_loose_usage(&env, usage_record(2)).await.unwrap();
                        done.store(true, Ordering::SeqCst);
                    }));
                    until("each writer waits", || {
                        write_gate::gate().waiting() == 1 && dbs.iter().all(|db| db.queued() == 1)
                    })
                    .await;
                    assert!(
                        !finished.load(Ordering::SeqCst),
                        "a writer ran during the pause"
                    );
                    writers.lock().unwrap().extend(started);
                })
            }
        }));
        let staged = tokio::time::timeout(DEADLINE, stage::make(ctx))
            .await
            .unwrap()
            .unwrap();
        let started: Vec<_> = writers.lock().unwrap().drain(..).collect();
        assert_eq!(started.len(), 3);
        for writer in started {
            tokio::time::timeout(DEADLINE, writer)
                .await
                .expect("a writer held by the pause finishes after it")
                .unwrap();
        }
        let copy = |rel: &str| staged.folder.join(rel);
        for db in ["local/state.db", "workspace-local/state.db"] {
            assert_eq!(quick_check(&copy(db)), "ok");
            assert!(has_key(&copy(db), "before"), "{db}");
            assert!(!has_key(&copy(db), "after"), "{db}");
        }
        assert!(has_key(&f.env.env.suite_state_db(), "after"));
        assert!(has_key(&f.ws_local.join("state.db"), "after"));
        let staged_usage = std::fs::read_to_string(copy("local/usage-loose.jsonl")).unwrap();
        let live_usage = std::fs::read_to_string(f.local().join("usage-loose.jsonl")).unwrap();
        assert!(!staged_usage.contains("\"n\":2"), "{staged_usage}");
        assert!(live_usage.contains("\"n\":2"), "{live_usage}");
    });
}

/// A store write running when the stage starts holds the pause back until it ends, so it is
/// in the stage whole.
#[test] // spec: OPS-074, ARCH-084
fn a_running_write_finishes_before_the_copy() {
    let _one = serial();
    let f = Fixture::new();
    runtime().block_on(async {
        let (go, wait) = tokio::sync::oneshot::channel::<()>();
        let env = f.env.env.clone();
        let running = tokio::spawn(write_gate::writing(async move {
            wait.await.unwrap();
            append_loose_usage(&env, usage_record(3)).await.unwrap();
        }));
        while write_gate::gate().in_flight() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let staging = tokio::spawn(stage::make(f.ctx()));
        // The pause waits on the gate for the write out to end.
        until("the stage's pause waits for the write", || {
            write_gate::gate().is_paused() && write_gate::gate().waiting() == 1
        })
        .await;
        assert!(
            !staging.is_finished(),
            "the stage didn't wait for the write"
        );
        go.send(()).unwrap();
        tokio::time::timeout(DEADLINE, running)
            .await
            .unwrap()
            .unwrap();
        let staged = tokio::time::timeout(DEADLINE, staging)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let usage = std::fs::read_to_string(staged.folder.join("local/usage-loose.jsonl")).unwrap();
        assert!(usage.contains("\"n\":3"), "{usage}");
    });
}

/// A write inside a write takes no second permit: a store append made inside a running write
/// while the stage waits for it doesn't deadlock.
#[test] // spec: ARCH-084
fn a_nested_write_while_the_stage_waits_does_not_deadlock() {
    let _one = serial();
    let f = Fixture::new();
    runtime().block_on(async {
        let ctx = f.ctx();
        let env = f.env.env.clone();
        let outer = write_gate::writing(async move {
            // Started under this write's permit, so the stage's pause waits for it.
            let staging = tokio::spawn(stage::make(ctx));
            while !write_gate::gate().is_paused() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            tokio::time::timeout(DEADLINE, append_loose_usage(&env, usage_record(4)))
                .await
                .expect("the nested write passes the pending pause")
                .unwrap();
            Some(staging)
        });
        let staging = tokio::time::timeout(DEADLINE, outer)
            .await
            .unwrap()
            .expect("the stage's task");
        let staged = tokio::time::timeout(DEADLINE, staging)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let usage = std::fs::read_to_string(staged.folder.join("local/usage-loose.jsonl")).unwrap();
        assert!(usage.contains("\"n\":4"), "{usage}");
    });
}

/// A running write that outlasts the drain deadline: the stage fails with `backup.busy`, leaves
/// no stage folder, and writes run again at once.
#[test] // spec: OPS-074, ARCH-084
fn a_write_that_outlasts_the_deadline_fails_the_stage_with_backup_busy() {
    let _one = serial();
    let f = Fixture::new();
    runtime().block_on(async {
        let (go, wait) = tokio::sync::oneshot::channel::<()>();
        let running = tokio::spawn(write_gate::writing(async move { wait.await.unwrap() }));
        while write_gate::gate().in_flight() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let mut ctx = f.ctx();
        ctx.drain_within = Duration::from_millis(200);
        let err = tokio::time::timeout(DEADLINE, stage::make(ctx))
            .await
            .unwrap()
            .unwrap_err();
        assert_eq!(err, StageError::Busy);
        assert_eq!(err.code(), "backup.busy");
        assert!(err.message().contains("busy writing"), "{}", err.message());
        assert!(!f.stage_folder().exists(), "the stage was left behind");
        assert!(!write_gate::gate().is_paused());
        tokio::time::timeout(DEADLINE, append_loose_usage(&f.env.env, usage_record(5)))
            .await
            .expect("writes run again after a busy stage")
            .unwrap();
        go.send(()).unwrap();
        running.await.unwrap();
    });
}

/// A copy that fails removes the stage, fails the run with `store.io` and resumes the writes.
#[test] // spec: OPS-074
fn a_failed_copy_removes_the_stage_and_fails_the_run() {
    let _one = serial();
    let f = Fixture::new();
    // A folder where the loose usage log should be: its copy fails.
    fsops::remove_file(&f.local().join("usage-loose.jsonl")).unwrap();
    fsops::ensure_dir(&f.local().join("usage-loose.jsonl").join("x")).unwrap();
    let err = runtime().block_on(stage::make(f.ctx())).unwrap_err();
    assert!(matches!(err, StageError::Io(_)), "{err:?}");
    assert_eq!(err.code(), "store.io");
    assert_owner_words("a failed copy", &err.message());
    let root = f.env.root().display().to_string();
    assert!(!err.message().contains(&root), "{}", err.message());
    assert!(!f.stage_folder().exists(), "the stage was left behind");
    assert!(!write_gate::gate().is_paused());
    // The databases were let go.
    runtime().block_on(async {
        tokio::time::timeout(DEADLINE, f.ws_db.set_done_once("x", 1))
            .await
            .unwrap()
            .unwrap();
    });
}

/// A state database whose copy can't be made fails the stage with `store.io`, in words that
/// name no path and hold none of SQLite's own (its message would), and the stage is removed.
#[test] // spec: OPS-074
fn a_database_copy_that_fails_names_no_path() {
    let _one = serial();
    let f = Fixture::new();
    let mut ctx = f.ctx();
    let target = f.stage_folder().join("local").join("state.db");
    ctx.while_paused = Some(Box::new(move || {
        Box::pin(async move {
            // A folder where the suite database's copy goes: VACUUM INTO can't open it.
            fsops::ensure_dir(&target.join("x")).unwrap();
        })
    }));
    let err = runtime().block_on(stage::make(ctx)).unwrap_err();
    assert!(matches!(err, StageError::Io(_)), "{err:?}");
    assert_eq!(err.code(), "store.io");
    let message = err.message();
    assert_owner_words("a failed database copy", &message);
    // Nor any of SQLite's own words: only the step that failed.
    assert_eq!(
        message,
        "The backup's copy of LILITH's data failed: a state database couldn't be copied and \
         checked"
    );
    for path in [f.env.root().display().to_string(), stage::STAGE_DIR.into()] {
        assert!(!message.contains(&path), "{message}");
    }
    assert!(!f.stage_folder().exists(), "the stage was left behind");
    assert!(!write_gate::gate().is_paused());
}

/// Another process appending to a log holds its append lock: the stage copies the log only
/// once the line is whole. The line is finished once the stage has found the lock held.
#[test] // spec: OPS-074, ARCH-081
fn a_log_is_copied_under_its_append_lock() {
    let _one = serial();
    let f = Fixture::new();
    let log = f.ws_local.join("picks.jsonl");
    let (held, wait_held) = std::sync::mpsc::channel();
    let (found, wait_found) = std::sync::mpsc::channel::<()>();
    let appender = std::thread::spawn(move || {
        let file = open_log(&log);
        let lock = hold_append_lock(&file);
        (&file).write_all(b"{\"half\":").unwrap();
        held.send(()).unwrap();
        // A stage that never looks at the lock copies the half line meanwhile, and the copy
        // fails the check below.
        let _ = wait_found.recv_timeout(DEADLINE);
        (&file).write_all(b"1}\n").unwrap();
        drop(lock);
    });
    wait_held.recv().unwrap();
    let mut ctx = f.ctx();
    let found = Mutex::new(found);
    ctx.log_locked = Some(Arc::new(move || {
        let _ = found
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(());
    }));
    let staged = runtime().block_on(stage::make(ctx)).unwrap();
    appender.join().unwrap();
    let copy = std::fs::read_to_string(staged.folder.join("workspace-local/picks.jsonl")).unwrap();
    assert!(copy.ends_with("{\"half\":1}\n"), "{copy}");
}

/// A log whose append lock another process holds past the store's retry budget (10 s) ends the
/// stage with `backup.busy`, as writes that don't drain do, not `store.io`: the stage is
/// removed and the writes resume.
#[test] // spec: OPS-074, ARCH-081
fn a_log_locked_past_the_retry_budget_ends_the_stage_busy() {
    let _one = serial();
    let f = Fixture::new();
    let log = f.ws_local.join("picks.jsonl");
    let (held, wait_held) = std::sync::mpsc::channel();
    let (done, wait_done) = std::sync::mpsc::channel::<()>();
    let appender = std::thread::spawn(move || {
        let file = open_log(&log);
        let lock = hold_append_lock(&file);
        held.send(()).unwrap();
        // Held until the stage has given up.
        let _ = wait_done.recv_timeout(Duration::from_secs(60));
        drop(lock);
    });
    wait_held.recv().unwrap();
    let error = runtime().block_on(stage::make(f.ctx())).unwrap_err();
    done.send(()).unwrap();
    appender.join().unwrap();
    assert_eq!(error, StageError::Busy);
    assert_eq!(error.code(), "backup.busy");
    assert!(!stage::folder(&f.env.env).exists(), "the stage is removed");
    assert!(!write_gate::gate().is_paused(), "the writes resumed");
}

/// Opens `path` as another process appending to the log would.
#[allow(clippy::disallowed_methods)] // an outside appender holding the log's append lock
fn open_log(path: &Path) -> std::fs::File {
    std::fs::OpenOptions::new()
        .read(true)
        .append(true)
        .open(path)
        .unwrap()
}

/// Takes the append lock of `file`, the lock the core's appends take.
#[allow(clippy::disallowed_methods)] // the outside appender's lock
fn hold_append_lock(file: &std::fs::File) -> lil_platform::fs::AppendLock<'_> {
    lil_platform::fs::try_lock_append(file)
        .unwrap()
        .expect("the lock is free")
}

/// A read that finds a stopped swap puts the backup back: a write, so it waits for a pause.
#[test] // spec: ARCH-074, ARCH-084
fn a_read_that_resolves_a_stopped_swap_waits_for_the_pause() {
    let _one = serial();
    let f = Fixture::new();
    let store = |fp: Arc<FailPoints>| {
        Arc::new(Store::new(
            f.ws.clone(),
            f.ws_db.clone(),
            fp,
            FakeClock::new(),
            Arc::new(SeqIds::new()),
            Arc::new(SystemProbe),
        ))
    };
    let rel = WsPath::parse("notes/a.txt").unwrap();
    let target = f.ws.join("notes").join("a.txt");
    runtime().block_on(async {
        store(FailPoints::none())
            .write(&rel, b"v1".to_vec(), Expect::New, Writer::Other)
            .await
            .unwrap();
        // The write stops between the fallback's renames: the old content is in the backup.
        let fp = Arc::new(FailPoints::parse("store.replace=unsupported").unwrap());
        fp.on(
            "store.between_renames",
            Box::new(|| Err(io::Error::other("the process stops here"))),
        );
        store(fp)
            .write(&rel, b"v2".to_vec(), Expect::Generated, Writer::Other)
            .await
            .expect_err("the write stops");
        assert!(!target.exists());
        let paused = write_gate::gate().pause(DRAIN_WITHIN).await.unwrap();
        let reader = tokio::spawn({
            let (store, rel) = (store(FailPoints::none()), rel.clone());
            async move { store.read(&rel).await }
        });
        until("the read's write waits on the gate", || {
            write_gate::gate().waiting() == 1
        })
        .await;
        assert!(
            !reader.is_finished(),
            "the swap was resolved during the pause"
        );
        assert!(!target.exists());
        drop(paused);
        let read = tokio::time::timeout(DEADLINE, reader)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(read.as_deref(), Some(&b"v1"[..]));
    });
}

#[test] // spec: OPS-074
fn the_pause_is_logged_in_milliseconds_with_no_path() {
    let _one = serial();
    let captured = captured();
    let f = Fixture::new();
    let staged = runtime().block_on(stage::make(f.ctx())).unwrap();
    let events = captured.0.lock().unwrap().clone();
    let pause = events
        .iter()
        .rev()
        .find(|(message, _)| message.contains("paused for the backup stage"))
        .unwrap_or_else(|| panic!("no pause line: {events:#?}"));
    assert_eq!(
        pause.1,
        [("paused_ms".to_string(), staged.paused_ms.to_string())]
    );
    let root = f.env.root().display().to_string();
    for (message, fields) in &events {
        assert!(!message.contains(&root), "{message}");
        for (_, value) in fields {
            assert!(!value.contains(&root), "{message}: {value}");
        }
    }
}

/// The restore's folders: a side folder with the token targets, and the new local data folder.
struct Restore {
    side: PathBuf,
    new_local: PathBuf,
    targets: Tokens,
}

fn restore_in(root: &Path) -> Restore {
    let side = root.join("side");
    let new_local = root.join("new-local");
    Restore {
        targets: Tokens {
            workspace: side.join("workspace"),
            data: side.join("settings"),
            local: side.join("local-data").join("suite"),
            workspace_local: new_local.clone(),
        },
        side,
        new_local,
    }
}

fn live_from(f: &Fixture) -> Tokens {
    Tokens {
        workspace: f.ws.clone(),
        data: f.env.env.data_dir(),
        local: f.local(),
        workspace_local: f.ws_local.clone(),
    }
}

#[test] // spec: OPS-075, OPS-087
fn overlay_restores_each_kind_to_its_token_path() {
    let _one = serial();
    let f = Fixture::new();
    let staged = runtime().block_on(stage::make(f.ctx())).unwrap();
    let r = restore_in(&f.env.root().join("restore"));
    let within = Within {
        side_folder: &r.side,
        new_local_data: Some(&r.new_local),
    };
    stage::overlay(
        &staged.map,
        &staged.folder,
        &live_from(&f),
        &r.targets,
        &within,
    )
    .unwrap();
    for (from, to) in [
        (
            staged
                .folder
                .join("workspace/projects/p/assets/a/a.manifest.json"),
            r.targets
                .workspace
                .join("projects/p/assets/a/a.manifest.json"),
        ),
        (
            staged.folder.join("workspace/lilith.yaml"),
            r.targets.workspace.join("lilith.yaml"),
        ),
        (
            staged.folder.join("local/usage-loose.jsonl"),
            r.targets.local.join("usage-loose.jsonl"),
        ),
        (
            staged.folder.join("local/state.db"),
            r.targets.local.join("state.db"),
        ),
        (
            staged.folder.join("workspace-local/state.db"),
            r.new_local.join("state.db"),
        ),
        (
            staged.folder.join("workspace-local/picks.jsonl"),
            r.new_local.join("picks.jsonl"),
        ),
        (
            f.ws_local.join("snapshots/chunks/c.chunk"),
            r.new_local.join("snapshots/chunks/c.chunk"),
        ),
        (
            f.ws_local.join("assistant/conv.jsonl"),
            r.new_local.join("assistant/conv.jsonl"),
        ),
        (
            f.ws_local.join("picks/thumbs/x.png"),
            r.new_local.join("picks/thumbs/x.png"),
        ),
    ] {
        assert_eq!(sha256_file(&from), sha256_file(&to), "{}", to.display());
    }
    // Nothing went anywhere else.
    let restore_root = f.env.root().join("restore");
    for file in files_under(&restore_root) {
        assert!(
            file.starts_with("side/") || file.starts_with("new-local/"),
            "{file}"
        );
    }
}

#[test] // spec: OPS-075, OPS-087
fn overlay_refuses_a_path_that_leaves_its_target_and_writes_nothing() {
    let _one = serial();
    let f = Fixture::new();
    let staged = runtime().block_on(stage::make(f.ctx())).unwrap();
    let r = restore_in(&f.env.root().join("restore"));
    let within = Within {
        side_folder: &r.side,
        new_local_data: Some(&r.new_local),
    };
    for bad in [
        "<workspace>/../escape.txt",
        "<workspace>/projects/../../escape.txt",
        "<workspace>/C:/escape.txt",
        "<nowhere>/x",
    ] {
        let mut map = staged.map.clone();
        let last = map.items.len() - 1;
        // Put the bad item last, so a refusal must come before anything is written.
        let item = map.items.iter().position(|i| i.staged.is_some()).unwrap();
        map.items.swap(item, last);
        map.items[last].restores_to = bad.to_string();
        let err =
            stage::overlay(&map, &staged.folder, &live_from(&f), &r.targets, &within).unwrap_err();
        assert!(matches!(err, StageError::Refused(_)), "{bad}: {err:?}");
        assert_owner_words(bad, &err.message());
        assert!(!f.env.root().join("restore").exists(), "{bad} wrote");
    }
    // A staged path that leaves the stage.
    let mut map = staged.map.clone();
    let item = map.items.iter().position(|i| i.staged.is_some()).unwrap();
    map.items[item].staged = Some("../outside".to_string());
    assert!(matches!(
        stage::overlay(&map, &staged.folder, &live_from(&f), &r.targets, &within),
        Err(StageError::Refused(_))
    ));
    assert!(!f.env.root().join("restore").exists());
}

#[test] // spec: OPS-075, OPS-087
fn overlay_refuses_a_target_outside_the_side_folder_and_the_new_local_data_folder() {
    let _one = serial();
    let f = Fixture::new();
    let staged = runtime().block_on(stage::make(f.ctx())).unwrap();
    let r = restore_in(&f.env.root().join("restore"));
    for (targets, new_local) in [
        // The live workspace as a target.
        (
            Tokens {
                workspace: f.ws.clone(),
                ..r.targets.clone()
            },
            Some(r.new_local.as_path()),
        ),
        // The live local data folder as a target.
        (
            Tokens {
                workspace_local: f.ws_local.clone(),
                ..r.targets.clone()
            },
            Some(r.new_local.as_path()),
        ),
        // No new local data folder: the workspace's local items have nowhere to go.
        (r.targets.clone(), None),
        // Only `<workspace-local>` may go to the new local data folder.
        (
            Tokens {
                workspace: r.new_local.join("workspace"),
                ..r.targets.clone()
            },
            Some(r.new_local.as_path()),
        ),
        (
            Tokens {
                local: r.new_local.join("suite"),
                ..r.targets.clone()
            },
            Some(r.new_local.as_path()),
        ),
    ] {
        let within = Within {
            side_folder: &r.side,
            new_local_data: new_local,
        };
        let before = files_under(&f.ws);
        let err = stage::overlay(
            &staged.map,
            &staged.folder,
            &live_from(&f),
            &targets,
            &within,
        )
        .unwrap_err();
        assert!(matches!(err, StageError::Refused(_)), "{err:?}");
        assert_owner_words("a target outside", &err.message());
        assert!(!f.env.root().join("restore").exists());
        assert_eq!(files_under(&f.ws), before);
    }
}

#[test] // spec: OPS-075
fn overlay_checks_each_staged_copy_against_the_map() {
    let _one = serial();
    let f = Fixture::new();
    let staged = runtime().block_on(stage::make(f.ctx())).unwrap();
    let mut map = staged.map.clone();
    // The last staged item, so every other item would be written first if the check came late.
    let item = map.items.iter().rposition(|i| i.staged.is_some()).unwrap();
    map.items[item].sha256 = Some("0".repeat(64));
    let r = restore_in(&f.env.root().join("restore"));
    let within = Within {
        side_folder: &r.side,
        new_local_data: Some(&r.new_local),
    };
    let err =
        stage::overlay(&map, &staged.folder, &live_from(&f), &r.targets, &within).unwrap_err();
    assert!(matches!(err, StageError::Io(_)), "{err:?}");
    assert_owner_words("a mismatch", &err.message());
    assert!(
        !f.env.root().join("restore").exists(),
        "a mismatch writes nothing"
    );
    let root = f.env.root().display().to_string();
    assert!(!err.message().contains(&root), "{}", err.message());
}
