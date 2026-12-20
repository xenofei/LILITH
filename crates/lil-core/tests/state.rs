//! The `state` module (CORE-004, CORE-005, QA-062): check-before-write opening, migrations,
//! idempotency rows, where the databases live, and how the core's startup reacts to a newer
//! or damaged suite `state.db` (spec Appendix D exit codes 5 and 6).
//!
//! Wall-clock durations here are failure deadlines only, never measurements (QA-031). Files
//! are written through `store::fsops`, like everything else in `lil-core` (ARCH-112).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use lil_core::state::{
    IdemBegin, SUITE_MIGRATIONS, StateDb, StateError, StateRegistry, StateScope,
    WORKSPACE_MIGRATIONS,
};
use lil_core::store::fsops;
use lil_core::workspace::WorkspaceRef;
use lil_core::{CoreConfig, CoreExit, start, start_in_thread};
use lil_platform::Env;
use lil_platform::process::SystemInspector;
use lil_testkit::files::write_file;
use lil_testkit::{CoreFixture, FakeClock, SeqIds, TestEnv, sha256_file};
use rusqlite::{Connection, OpenFlags};

/// A failure deadline only, never a measurement (QA-031).
const DEADLINE: Duration = Duration::from_secs(30);
/// Thirty days, the age after which `done` rows are pruned.
const THIRTY_DAYS: i64 = 30 * 24 * 60 * 60;

fn no_fatal() -> Arc<dyn Fn(&str) + Send + Sync> {
    Arc::new(|what: &str| panic!("unexpected fatal report: {what}"))
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a tokio runtime")
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .expect("after 1970")
        .as_secs()
        .try_into()
        .expect("fits i64")
}

fn known() -> i64 {
    i64::try_from(SUITE_MIGRATIONS.len()).expect("fits i64")
}

/// Opens `path` read-only, outside the core (ruling P8).
fn read_only(path: &Path) -> Connection {
    Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .unwrap_or_else(|e| panic!("cannot open {} read-only: {e}", path.display()))
}

/// The idempotency rows of `path` as `(scope, key, state)`, read-only.
fn rows(path: &Path) -> Vec<(String, String, String)> {
    let db = read_only(path);
    let mut stmt = db
        .prepare("SELECT scope, key, state FROM idempotency ORDER BY scope, key")
        .expect("prepare");
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

/// An in-process core configuration with the fake clock and ids (QA-031).
fn config(env: &TestEnv) -> CoreConfig {
    CoreConfig {
        clock: FakeClock::new(),
        ids: Arc::new(SeqIds::new()),
        inspector: Arc::new(SystemInspector),
        test_parent_pid: None,
        ..CoreConfig::for_env(env.env.clone()).expect("core config")
    }
}

#[test] // spec: CORE-004
fn fresh_db_is_migrated_with_wal_full_sync_and_busy_timeout() {
    let env = TestEnv::with_label("Ünïcödé space");
    let path = env.root().join("fresh").join("state.db");
    assert!(!path.parent().unwrap().exists());

    let db = StateDb::open(&path, StateScope::Suite, no_fatal()).expect("open a fresh db");
    let d = runtime().block_on(db.diagnostics()).expect("diagnostics");
    assert_eq!(d.synchronous, 2, "synchronous=FULL");
    assert_eq!(d.journal_mode, "wal");
    assert_eq!(d.busy_timeout_ms, 5000);
    assert_eq!(d.user_version, known());
    assert_eq!(db.schema_version(), known());
    assert_eq!(db.path(), path);
    assert!(path.is_file());

    let ws = StateDb::open(
        &env.root().join("ws").join("state.db"),
        StateScope::Workspace,
        no_fatal(),
    )
    .expect("open a fresh workspace db");
    let expected = i64::try_from(WORKSPACE_MIGRATIONS.len()).unwrap();
    assert_eq!(ws.schema_version(), expected);
}

#[test] // spec: QA-062
fn newer_schema_is_refused_and_file_untouched() {
    let env = TestEnv::new();
    for wal in [false, true] {
        let path = env
            .root()
            .join(if wal { "wal" } else { "rollback" })
            .join("state.db");
        env.write_state_db_version(&path, known() + 1, wal);
        let before = sha256_file(&path);

        let err = StateDb::open(&path, StateScope::Suite, no_fatal())
            .expect_err("a newer database must be refused");
        assert_eq!(
            err,
            StateError::TooNew {
                found: known() + 1,
                known: known()
            },
            "wal={wal}"
        );
        assert_eq!(
            sha256_file(&path),
            before,
            "wal={wal}: the file was changed"
        );
        let mode: String = read_only(&path)
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, if wal { "wal" } else { "delete" }, "wal={wal}");
    }
}

#[test] // spec: CORE-004
fn corrupt_file_is_refused_and_kept() {
    let env = TestEnv::new();
    let path = env.root().join("damaged").join("state.db");
    fsops::ensure_dir(path.parent().unwrap()).unwrap();
    write_file(&path, &[0xAB_u8; 4096]);
    let before = sha256_file(&path);

    let err = StateDb::open(&path, StateScope::Suite, no_fatal())
        .expect_err("a damaged database must be refused");
    assert!(matches!(err, StateError::Corrupt(_)), "{err:?}");
    assert_eq!(sha256_file(&path), before, "the file was changed");
    assert!(path.is_file(), "the file must be kept");
}

#[test] // spec: CORE-004
fn reopen_at_current_version_is_a_no_op() {
    let env = TestEnv::new();
    let path = env.root().join("state.db");
    drop(StateDb::open(&path, StateScope::Suite, no_fatal()).expect("first open"));
    let before = sha256_file(&path);

    let db = StateDb::open(&path, StateScope::Suite, no_fatal()).expect("reopen");
    assert_eq!(db.schema_version(), known());
    drop(db);
    assert_eq!(sha256_file(&path), before, "reopening changed the file");
}

#[test] // spec: CORE-004
fn wal_left_by_a_crashed_core_is_recovered() {
    let env = TestEnv::new();
    let live = env.root().join("live").join("state.db");
    let db = StateDb::open(&live, StateScope::Suite, no_fatal()).expect("open");
    runtime().block_on(async {
        assert_eq!(
            db.idem_begin("cli|none", "k", "h", now_secs())
                .await
                .unwrap(),
            IdemBegin::Fresh
        );
        db.idem_finish("cli|none", "k", Some(("{}".into(), now_secs())))
            .await
            .unwrap();
    });

    // A crash: the database and its WAL as they are while the core still runs (nothing
    // checkpointed), without the shared-memory index.
    let crashed = env.root().join("crashed").join("state.db");
    fsops::ensure_dir(crashed.parent().unwrap()).unwrap();
    for suffix in ["", "-wal"] {
        let from = PathBuf::from(format!("{}{suffix}", live.display()));
        let to = PathBuf::from(format!("{}{suffix}", crashed.display()));
        let bytes = std::fs::read(&from).unwrap();
        if suffix == "-wal" {
            assert!(!bytes.is_empty(), "the WAL holds the writes");
        }
        write_file(&to, &bytes);
    }
    drop(db);

    let db = StateDb::open(&crashed, StateScope::Suite, no_fatal())
        .expect("a database left by a crashed core opens");
    assert_eq!(db.schema_version(), known());
    assert_eq!(
        runtime()
            .block_on(db.idem_begin("cli|none", "k", "h", now_secs()))
            .unwrap(),
        IdemBegin::Replay("{}".into())
    );
}

#[test] // spec: CORE-016
fn idempotency_lifecycle() {
    let env = TestEnv::new();
    let path = env.root().join("state.db");
    let db = StateDb::open(&path, StateScope::Suite, no_fatal()).expect("open");
    let now = now_secs();
    let outcome = r#"{"status":"ok","structured":{"label":"Ünïcödé space"},"artifacts":[],"summary_text":"done"}"#;
    runtime().block_on(async {
        assert_eq!(
            db.idem_begin("cli|none", "k1", "h1", now).await.unwrap(),
            IdemBegin::Fresh
        );
        db.idem_finish("cli|none", "k1", Some((outcome.to_string(), now)))
            .await
            .unwrap();
        match db.idem_begin("cli|none", "k1", "h1", now).await.unwrap() {
            IdemBegin::Replay(stored) => assert_eq!(stored.as_bytes(), outcome.as_bytes()),
            other => panic!("expected Replay, got {other:?}"),
        }
        assert_eq!(
            db.idem_begin("cli|none", "k1", "h2", now).await.unwrap(),
            IdemBegin::Conflict
        );

        // The same key in another scope is another row.
        assert_eq!(
            db.idem_begin("mcp|none", "k1", "h2", now).await.unwrap(),
            IdemBegin::Fresh
        );
        assert_eq!(
            db.idem_begin("mcp|none", "k1", "h2", now).await.unwrap(),
            IdemBegin::InProgress
        );
        assert_eq!(
            db.idem_begin("mcp|none", "k1", "h3", now).await.unwrap(),
            IdemBegin::Conflict
        );
        db.idem_finish("mcp|none", "k1", None).await.unwrap();
        assert_eq!(
            db.idem_begin("mcp|none", "k1", "h3", now).await.unwrap(),
            IdemBegin::Fresh
        );
    });
    assert_eq!(
        rows(&path),
        vec![
            ("cli|none".into(), "k1".into(), "done".into()),
            ("mcp|none".into(), "k1".into(), "running".into()),
        ]
    );
}

/// A finished key expires 7 days after it finished, not after it began: a retry then is a new
/// call. A key whose call still runs, or whose stored outcome waits on a confirmation, never
/// expires this way.
#[test] // spec: CORE-016
fn a_finished_key_expires_7_days_after_it_finished() {
    const SEVEN_DAYS: i64 = 7 * 24 * 60 * 60;
    let env = TestEnv::new();
    let path = env.root().join("state.db");
    let db = StateDb::open(&path, StateScope::Suite, no_fatal()).expect("open");
    let began = now_secs();
    // Each call finishes a day after it began.
    let finished = began + 24 * 60 * 60;
    let pending = r#"{"status":"pending_confirmation","confirmation_id":"c1","retry_token":"w","expires_at":"x","covers":["confirm"]}"#;
    runtime().block_on(async {
        for (key, outcome) in [("done", "{}"), ("waits", pending)] {
            assert_eq!(
                db.idem_begin("cli|none", key, "h", began).await.unwrap(),
                IdemBegin::Fresh
            );
            db.idem_finish("cli|none", key, Some((outcome.into(), finished)))
                .await
                .unwrap();
        }
        assert_eq!(
            db.idem_begin("cli|none", "runs", "h", began).await.unwrap(),
            IdemBegin::Fresh
        );

        let last = finished + SEVEN_DAYS - 1;
        assert_eq!(
            db.idem_begin("cli|none", "done", "h", last).await.unwrap(),
            IdemBegin::Replay("{}".into()),
            "7 days from its start, but not from its finish"
        );
        let later = finished + SEVEN_DAYS;
        assert_eq!(
            db.idem_begin("cli|none", "done", "h", later).await.unwrap(),
            IdemBegin::Fresh,
            "a retry 7 days after it finished is a new call"
        );
        // Even with other arguments: the old call is gone.
        db.idem_finish("cli|none", "done", None).await.unwrap();
        assert_eq!(
            db.idem_begin("cli|none", "done", "h2", later)
                .await
                .unwrap(),
            IdemBegin::Fresh
        );
        assert_eq!(
            db.idem_begin("cli|none", "waits", "h", later)
                .await
                .unwrap(),
            IdemBegin::Replay(pending.into()),
            "a key waiting on a confirmation stays"
        );
        assert_eq!(
            db.idem_begin("cli|none", "runs", "h", later).await.unwrap(),
            IdemBegin::InProgress,
            "a running key stays"
        );
    });
}

#[test] // spec: CORE-016
fn running_rows_are_released_on_reopen() {
    let env = TestEnv::new();
    let path = env.root().join("state.db");
    let now = now_secs();
    {
        let db = StateDb::open(&path, StateScope::Suite, no_fatal()).expect("open");
        runtime().block_on(async {
            assert_eq!(
                db.idem_begin("cli|none", "running", "h", now)
                    .await
                    .unwrap(),
                IdemBegin::Fresh
            );
            for (key, at) in [("old", now - THIRTY_DAYS - 60), ("recent", now - 60)] {
                assert_eq!(
                    db.idem_begin("cli|none", key, "h", at).await.unwrap(),
                    IdemBegin::Fresh
                );
                db.idem_finish("cli|none", key, Some(("{}".into(), at)))
                    .await
                    .unwrap();
            }
        });
    }
    assert_eq!(rows(&path).len(), 3);

    let db = StateDb::open(&path, StateScope::Suite, no_fatal()).expect("reopen");
    // The call that died with the earlier core is released. Old outcomes wait for the next
    // `idem_begin`, which prunes by the caller's clock.
    assert_eq!(
        rows(&path),
        vec![
            ("cli|none".into(), "old".into(), "done".into()),
            ("cli|none".into(), "recent".into(), "done".into()),
        ]
    );
    runtime().block_on(async {
        assert_eq!(
            db.idem_begin("cli|none", "running", "h", now)
                .await
                .unwrap(),
            IdemBegin::Fresh
        );
        // The 30-day-old outcome is gone, so its key is fresh again.
        assert_eq!(
            db.idem_begin("cli|none", "old", "h", now).await.unwrap(),
            IdemBegin::Fresh
        );
        assert_eq!(
            db.idem_begin("cli|none", "recent", "h", now).await.unwrap(),
            IdemBegin::Replay("{}".into())
        );
    });
}

#[test] // spec: CORE-016
fn prune_uses_the_callers_clock() {
    // Rows stamped by a clock far ahead of the system clock (a `FakeClock` starts in 2027)
    // are pruned only when that same clock says they are 30 days old.
    let env = TestEnv::new();
    let path = env.root().join("state.db");
    let db = StateDb::open(&path, StateScope::Suite, no_fatal()).expect("open");
    let fake_now = now_secs() + 400 * 24 * 60 * 60;
    // A stored `pending_confirmation`, which the 7-day expiry of a finished key leaves alone.
    let pending = r#"{"status":"pending_confirmation","confirmation_id":"c1","retry_token":"k","expires_at":"x","covers":["confirm"]}"#;
    runtime().block_on(async {
        assert_eq!(
            db.idem_begin("cli|none", "k", "h", fake_now).await.unwrap(),
            IdemBegin::Fresh
        );
        db.idem_finish("cli|none", "k", Some((pending.into(), fake_now)))
            .await
            .unwrap();
        // 29 days later by the same clock: still replayed.
        let later = fake_now + THIRTY_DAYS - 24 * 60 * 60;
        assert_eq!(
            db.idem_begin("cli|none", "k", "h", later).await.unwrap(),
            IdemBegin::Replay(pending.into())
        );
        // 31 days later: pruned, so the key is fresh.
        let much_later = fake_now + THIRTY_DAYS + 24 * 60 * 60;
        assert_eq!(
            db.idem_begin("cli|none", "k", "h", much_later)
                .await
                .unwrap(),
            IdemBegin::Fresh
        );
    });
    drop(db);
    // Reopening by the system clock prunes nothing the fake clock stamped.
    let db = StateDb::open(&path, StateScope::Suite, no_fatal()).expect("reopen");
    runtime().block_on(async {
        assert_eq!(
            db.idem_begin("cli|none", "j", "h", fake_now).await.unwrap(),
            IdemBegin::Fresh
        );
        db.idem_finish("cli|none", "j", Some(("{}".into(), fake_now)))
            .await
            .unwrap();
    });
    drop(db);
    let db = StateDb::open(&path, StateScope::Suite, no_fatal()).expect("reopen");
    drop(db);
    assert_eq!(
        rows(&path),
        vec![("cli|none".into(), "j".into(), "done".into())],
        "the running row k is released on reopen; j is kept"
    );
}

/// `ws` as a resolved workspace: its canonical path without `\\?\`, and its id.
fn workspace_ref(ws: &Path) -> WorkspaceRef {
    let canonical = std::fs::canonicalize(ws).expect("canonicalize");
    let text = canonical.to_string_lossy().into_owned();
    let path = PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text));
    WorkspaceRef {
        id: Env::workspace_hash(&canonical),
        path,
    }
}

#[test] // spec: CORE-005
fn databases_live_where_core_005_says() {
    let env = TestEnv::with_label("Ünïcödé space");
    let reg = StateRegistry::open(&env.env, no_fatal()).expect("open the registry");
    assert_eq!(reg.suite().path(), env.env.suite_state_db());
    assert_eq!(
        env.env.suite_state_db(),
        env.env.local_dir().join("state.db")
    );
    assert!(env.env.suite_state_db().is_file());

    let ws = workspace_ref(&env.make_workspace("alpha"));
    let rt = runtime();
    let a = rt
        .block_on(reg.for_workspace(&ws, lil_core::workspace::Access::ReadWrite))
        .expect("the workspace db");
    let expected = env
        .env
        .workspace_local_dir(&ws.path)
        .expect("workspace_local_dir")
        .join("state.db");
    assert_eq!(a.path(), expected);
    assert!(expected.is_file());
    // Cached: one actor per database (QA-012).
    let again = rt
        .block_on(reg.for_workspace(&ws, lil_core::workspace::Access::ReadWrite))
        .expect("the workspace db again");
    assert!(Arc::ptr_eq(&a, &again));
}

#[test] // spec: ARCH-026, CORE-016
fn losing_core_never_touches_state_db() {
    let env = TestEnv::new();
    let winner = start_in_thread(config(&env));
    let path = env.env.suite_state_db();
    let state = winner.core().state();
    assert_eq!(state.suite().path(), path);
    assert_eq!(
        runtime()
            .block_on(state.suite().idem_begin("cli|none", "k", "h", now_secs()))
            .unwrap(),
        IdemBegin::Fresh
    );
    let running = vec![("cli|none".into(), "k".into(), "running".into())];
    assert_eq!(rows(&path), running);
    let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
    // The row is in the WAL (nothing checkpointed yet): a loser that touched the database
    // would change the `-wal` file too.
    let wal = PathBuf::from(format!("{}-wal", path.display()));
    let wal_mtime = std::fs::metadata(&wal).unwrap().modified().unwrap();

    // A second in-process `start` on the same env loses the pipe and touches nothing.
    let lost = runtime()
        .block_on(start(config(&env)))
        .expect_err("a second core must not start");
    assert_eq!(lost, CoreExit::AlreadyRunning);

    // So does a real `lil-core` process: exit 3, before its log folder exists.
    let loser = CoreFixture::spawn_raw(&env);
    assert_eq!(loser.wait_exit(DEADLINE), Some(3));
    assert!(
        !env.env.logs_dir().exists(),
        "the losing core created {}",
        env.env.logs_dir().display()
    );

    assert_eq!(rows(&path), running, "the winner's running row was deleted");
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        mtime,
        "the losing cores changed {}",
        path.display()
    );
    assert_eq!(
        std::fs::metadata(&wal).unwrap().modified().unwrap(),
        wal_mtime,
        "the losing cores changed {}",
        wal.display()
    );
}

#[test] // spec: QA-062, CORE-004
fn startup_maps_state_errors_to_exit_codes() {
    // Newer → 6.
    let env = TestEnv::new();
    let db = env.env.suite_state_db();
    env.write_state_db_version(&db, known() + 1, true);
    let before = sha256_file(&db);
    let core = CoreFixture::spawn_raw(&env);
    assert_eq!(core.wait_exit(DEADLINE), Some(6), "a newer state.db");
    assert_eq!(sha256_file(&db), before);
    assert_log_names(&env, "newer");

    // Damaged → 5.
    let env = TestEnv::new();
    let db = env.env.suite_state_db();
    fsops::ensure_dir(db.parent().unwrap()).unwrap();
    write_file(&db, &[0xAB_u8; 4096]);
    let before = sha256_file(&db);
    let core = CoreFixture::spawn_raw(&env);
    assert_eq!(core.wait_exit(DEADLINE), Some(5), "a damaged state.db");
    assert_eq!(sha256_file(&db), before);
    assert_log_names(&env, "damaged");

    // Anything else → 2: here a folder where the database should be.
    let env = TestEnv::new();
    fsops::ensure_dir(&env.env.suite_state_db()).unwrap();
    let core = CoreFixture::spawn_raw(&env);
    assert_eq!(core.wait_exit(DEADLINE), Some(2), "an unopenable state.db");
    assert_log_names(&env, "cannot open");
}

/// Some log file of `env`'s core names the suite `state.db` in a line containing `what`.
fn assert_log_names(env: &TestEnv, what: &str) {
    let logs = env.env.logs_dir();
    let text: String = std::fs::read_dir(&logs)
        .unwrap_or_else(|e| panic!("cannot list {}: {e}", logs.display()))
        .map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap())
        .collect();
    assert!(
        text.lines()
            .any(|l| l.contains("state.db") && l.contains(what)),
        "no log line names state.db with `{what}`:\n{text}"
    );
}

#[test] // spec: QA-062, CORE-004
fn newer_schema_is_refused_and_untouched_with_a_live_wal() {
    let env = TestEnv::new();
    let path = env.root().join("live-wal").join("state.db");
    env.write_state_db_version(&path, known() + 1, true);
    // Another connection keeps committed frames in the WAL, uncheckpointed, while the core
    // checks the file: the newer `user_version` is only in those frames.
    let live = Connection::open(&path).expect("a live connection");
    live.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
    live.execute_batch("CREATE TABLE held (x); INSERT INTO held VALUES (1);")
        .unwrap();
    live.pragma_update(None, "user_version", known() + 2)
        .unwrap();
    let wal = PathBuf::from(format!("{}-wal", path.display()));
    assert!(
        std::fs::metadata(&wal).unwrap().len() > 0,
        "the WAL holds the frames"
    );
    let (db_before, wal_before) = (sha256_file(&path), sha256_file(&wal));

    let err = StateDb::open(&path, StateScope::Suite, no_fatal())
        .expect_err("a newer database must be refused");
    assert_eq!(
        err,
        StateError::TooNew {
            found: known() + 2,
            known: known()
        }
    );
    assert_eq!(sha256_file(&path), db_before, "the database file changed");
    assert_eq!(sha256_file(&wal), wal_before, "the WAL changed");
    let held: i64 = live
        .query_row("SELECT count(*) FROM held", [], |r| r.get(0))
        .expect("the live connection still sees its frames");
    assert_eq!(held, 1);
    drop(live);
}

#[test] // spec: CORE-016, QA-012
fn replay_of_a_null_outcome_is_core_bug() {
    let env = TestEnv::new();
    let path = env.env.suite_state_db();
    drop(StateDb::open(&path, StateScope::Suite, no_fatal()).expect("create the suite db"));
    // A `done` row whose outcome is NULL (a damaged row): `idem_begin` reads it as `Replay("")`.
    let args = serde_json::json!({"label": "null"});
    let hash =
        lil_protocol::args_hash(&serde_json::json!({"name": "test.write", "arguments": args}));
    let fake_now = 1_800_000_000_i64; // FakeClock's UTC start, so the row isn't pruned.
    {
        let db = Connection::open(&path).unwrap();
        db.execute(
            "INSERT INTO idempotency (scope, key, args_hash, state, outcome, created_utc)
             VALUES ('cli|none', 'k-null', ?1, 'done', NULL, ?2)",
            rusqlite::params![hash, fake_now],
        )
        .unwrap();
    }
    {
        let db = StateDb::open(&path, StateScope::Suite, no_fatal()).unwrap();
        assert_eq!(
            runtime()
                .block_on(db.idem_begin("cli|none", "k-null", &hash, fake_now))
                .unwrap(),
            IdemBegin::Replay(String::new())
        );
    }

    let _core = start_in_thread(config(&env));
    let mut pipe = lil_testkit::RawPipe::connect(&env);
    let hello = pipe.hello(serde_json::json!({}));
    assert_eq!(hello["result"]["status"], "ok", "{hello}");
    let replayed = pipe.tool("test.write", args, Some("k-null"));
    assert_eq!(replayed["status"], "error", "{replayed}");
    assert_eq!(replayed["error"]["code"], "core.bug", "{replayed}");
    // The tool did not run: a fresh key is its first execution.
    let fresh = pipe.tool(
        "test.write",
        serde_json::json!({"label": "null"}),
        Some("k-fresh"),
    );
    assert_eq!(fresh["structured"]["executions"], 1, "{fresh}");
}

#[test] // spec: CORE-016
fn idem_finish_on_a_missing_row_is_an_error() {
    let env = TestEnv::new();
    let path = env.root().join("state.db");
    let db = StateDb::open(&path, StateScope::Suite, no_fatal()).expect("open");
    let now = now_secs();
    runtime().block_on(async {
        for outcome in [None, Some(("{}".to_string(), now))] {
            let err = db
                .idem_finish("cli|none", "never-begun", outcome.clone())
                .await
                .expect_err("finishing a row that doesn't exist is an error");
            let StateError::Io(why) = &err else {
                panic!("expected StateError::Io, got {err:?}");
            };
            assert!(why.starts_with("no idempotency row"), "{why}");
        }
        // A row that is `done` already isn't `running` either.
        assert_eq!(
            db.idem_begin("cli|none", "k", "h", now).await.unwrap(),
            IdemBegin::Fresh
        );
        db.idem_finish("cli|none", "k", Some(("{}".into(), now)))
            .await
            .unwrap();
        assert!(matches!(
            db.idem_finish("cli|none", "k", None).await,
            Err(StateError::Io(_))
        ));
    });
    assert_eq!(
        rows(&path),
        vec![("cli|none".into(), "k".into(), "done".into())]
    );
}

/// A suite `state.db` from before plan 4a (migration 8) holding a job row migrates to 9 (Task
/// 6's `JOBS_V2`), and the row reads back with the derived values: the batch of its own job id,
/// index 0, its `seq` as its place in its class, and the origin its idempotency scope names.
#[test] // spec: CORE-004, CORE-117, CORE-160
fn old_rows_read_with_derived_batch_and_origin() {
    let env = TestEnv::new();
    let path = env.root().join("old").join("state.db");
    env.write_state_db_version(&path, 8, true);
    let db = Connection::open(&path).expect("open the old database");
    for m in &SUITE_MIGRATIONS[..8] {
        db.execute_batch(m).expect("an earlier migration");
    }
    db.execute(
        "INSERT INTO jobs (job_id, kind, lane, priority, module, args, status, substatus,
             attempt, created_utc, updated_utc, trace_id, idem_scope, args_hash, expected_secs,
             expected_output_bytes, external_side_effects)
         VALUES ('j_00000000000000a7', 'test.job', 'cpu', 'user', 'test', '{}', 'succeeded',
             NULL, 1, 10, 20, 't', 'ui:image|none', 'h', 0, 0, 0)",
        [],
    )
    .expect("an old job row");
    db.close().expect("close");

    let migrated = StateDb::open(&path, StateScope::Suite, no_fatal()).expect("migrate");
    assert_eq!(migrated.schema_version(), known());
    let row = runtime()
        .block_on(lil_core::jobs::record::get(&migrated, "j_00000000000000a7"))
        .expect("read")
        .expect("the row");
    assert_eq!(row.batch_id, "b_00000000000000a7");
    assert_eq!(row.batch_index, 0);
    assert_eq!(row.order_key, row.seq);
    let summary = row.summary(None);
    assert_eq!(
        serde_json::to_value(&summary.origin).unwrap(),
        serde_json::json!({"surface": "panel", "id": "image"})
    );
    assert_eq!(
        (summary.batch_id.as_str(), summary.index),
        ("b_00000000000000a7", 0)
    );
    assert!(summary.status_seq.is_empty(), "no history before plan 4a");
    migrated.close();
}

/// A suite `state.db` at 9 holding a cached model hash migrates to 10 (Task 8's
/// `ENGINE_RECORDS`): the row keeps its hash, has no family and is marked unread, so the next
/// inventory reads its header once; `engine_captures` is keyed by engine and time.
#[test] // spec: CORE-004, CORE-130, CORE-164
fn migration_10_adds_family_and_captures() {
    let env = TestEnv::new();
    let path = env.root().join("old9").join("state.db");
    env.write_state_db_version(&path, 9, true);
    let db = Connection::open(&path).expect("open the old database");
    for m in &SUITE_MIGRATIONS[..9] {
        db.execute_batch(m).expect("an earlier migration");
    }
    db.execute(
        "INSERT INTO model_hashes (path, size, mtime, file_id, sha256)
         VALUES ('C:\\comfy\\models\\a.safetensors', 4, 7, 'v-f', 'abc')",
        [],
    )
    .expect("an old hash row");
    db.close().expect("close");

    let migrated = StateDb::open(&path, StateScope::Suite, no_fatal()).expect("migrate");
    // Migrated through 10 to the newest (17, a removed flag on the new backup drives whose
    // sheet nobody saw).
    assert_eq!(migrated.schema_version(), 17);
    assert_eq!(known(), 17);
    assert_eq!(lil_schema::SUITE_STATE_SCHEMA, 17);
    migrated.close();
    let db = read_only(&path);
    let row: (String, Option<String>, i64) = db
        .query_row(
            "SELECT sha256, family, family_read FROM model_hashes",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("the row");
    assert_eq!(row, ("abc".to_string(), None, 0));
    let columns: Vec<String> = db
        .prepare("SELECT name FROM pragma_table_info('engine_captures') ORDER BY cid")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(columns, ["engine", "captured_utc", "capture"]);
    drop(db);
    let db = Connection::open(&path).unwrap();
    let insert = |at: i64| {
        db.execute(
            "INSERT INTO engine_captures (engine, captured_utc, capture) VALUES ('comfyui', ?1, '{}')",
            [at],
        )
    };
    insert(1).unwrap();
    assert!(insert(1).is_err(), "one capture per engine and time");
    insert(2).unwrap();
}

/// Writes `path` as a `state.db` at schema `version` (the first `version` of `migrations`)
/// holding one idempotency row, key `old`.
fn old_state_db(env: &TestEnv, path: &Path, migrations: &[&str], version: usize) {
    env.write_state_db_version(path, i64::try_from(version).unwrap(), true);
    let db = Connection::open(path).expect("open the old database");
    for m in &migrations[..version] {
        db.execute_batch(m).expect("an earlier migration");
    }
    db.execute(
        "INSERT INTO idempotency (scope, key, args_hash, state, created_utc)
         VALUES ('cli|none', 'old', 'h', 'done', 1)",
        [],
    )
    .expect("an old row");
    db.close().expect("close");
}

/// The files under `pre-migration`, as `(folder, file)`, sorted.
fn pre_migration_copies(env: &TestEnv) -> Vec<(String, String)> {
    let root = env.env.pre_migration_dir();
    let mut found = Vec::new();
    let Ok(folders) = std::fs::read_dir(&root) else {
        return found;
    };
    for folder in folders {
        let folder = folder.unwrap();
        for file in std::fs::read_dir(folder.path()).unwrap() {
            found.push((
                folder.file_name().to_string_lossy().into_owned(),
                file.unwrap().file_name().to_string_lossy().into_owned(),
            ));
        }
    }
    found.sort();
    found
}

/// `user_version` and the idempotency keys of `path`, read-only.
fn version_and_keys(path: &Path) -> (i64, Vec<String>) {
    let db = read_only(path);
    let version = db
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    let keys = db
        .prepare("SELECT key FROM idempotency ORDER BY key")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    (version, keys)
}

/// Before a pending migration, the suite's and a workspace's `state.db` are copied to
/// `pre-migration\<utc>\` under names that don't collide; each copy opens at the old schema
/// with the old rows. With nothing pending, nothing is copied.
#[test] // spec: OPS-082, OPS-083, CORE-004
fn a_pending_migration_is_copied_first() {
    let env = TestEnv::new();
    let suite = env.env.suite_state_db();
    old_state_db(&env, &suite, SUITE_MIGRATIONS, 8);
    let ws = workspace_ref(&env.make_workspace("alpha"));
    let ws_db = env
        .env
        .workspace_local_dir(&ws.path)
        .unwrap()
        .join("state.db");
    old_state_db(&env, &ws_db, WORKSPACE_MIGRATIONS, 8);

    let reg = StateRegistry::open(&env.env, no_fatal()).expect("migrate the suite db");
    assert_eq!(reg.suite().schema_version(), known());
    let copies = pre_migration_copies(&env);
    assert_eq!(copies.len(), 1, "{copies:?}");
    let (stamp, file) = &copies[0];
    assert_eq!(file, "suite-state.db");
    assert_eq!(stamp.len(), 16, "a compact UTC stamp: {stamp}");
    assert!(
        stamp.ends_with('Z') && stamp.as_bytes()[8] == b'T',
        "{stamp}"
    );
    let copy = env.env.pre_migration_dir().join(stamp).join(file);
    assert_eq!(version_and_keys(&copy), (8, vec!["old".to_string()]));

    let db = runtime()
        .block_on(reg.for_workspace(&ws, lil_core::workspace::Access::ReadWrite))
        .expect("migrate the workspace db");
    assert_eq!(
        db.schema_version(),
        i64::try_from(WORKSPACE_MIGRATIONS.len()).unwrap()
    );
    let copies = pre_migration_copies(&env);
    let ws_file = format!("workspace-{}-state.db", ws.id);
    let (stamp, _) = copies
        .iter()
        .find(|(_, f)| *f == ws_file)
        .unwrap_or_else(|| panic!("no workspace copy: {copies:?}"));
    let copy = env.env.pre_migration_dir().join(stamp).join(&ws_file);
    assert_eq!(version_and_keys(&copy), (8, vec!["old".to_string()]));
    reg.close();

    // Nothing pending: nothing copied.
    let reg = StateRegistry::open(&env.env, no_fatal()).expect("reopen");
    runtime()
        .block_on(reg.for_workspace(&ws, lil_core::workspace::Access::ReadWrite))
        .expect("reopen the workspace db");
    reg.close();
    assert_eq!(pre_migration_copies(&env), copies);
}

/// A copy that can't be made (here the `pre-migration` folder's place is taken by a file)
/// stops the open before any migration: the database keeps its bytes and schema, and the
/// error says why.
#[test] // spec: OPS-083, OPS-082
fn a_failed_copy_leaves_the_database_unmigrated() {
    let env = TestEnv::new();
    let suite = env.env.suite_state_db();
    old_state_db(&env, &suite, SUITE_MIGRATIONS, 8);
    let before = sha256_file(&suite);
    write_file(
        &env.env.pre_migration_dir(),
        b"a file where the folder goes",
    );

    let err = StateRegistry::open(&env.env, no_fatal()).expect_err("the copy fails");
    let StateError::Io(why) = &err else {
        panic!("not an Io error: {err:?}");
    };
    assert!(why.contains("the migration didn't start"), "{why}");
    assert!(why.contains("before its migration"), "{why}");
    assert_eq!(version_and_keys(&suite), (8, vec!["old".to_string()]));
    assert_eq!(sha256_file(&suite), before, "the database is untouched");
}

/// A migration's copy removes the copies older than 90 days, and leaves younger ones and
/// folders that aren't copies.
#[test] // spec: OPS-082
fn copies_older_than_90_days_are_pruned() {
    const DAY: i64 = 24 * 60 * 60;
    let env = TestEnv::new();
    let root = env.env.pre_migration_dir();
    let old = lil_schema::time::compact(now_secs() - 91 * DAY);
    let young = lil_schema::time::compact(now_secs() - 89 * DAY);
    for folder in [old.as_str(), young.as_str(), "20000101 notes"] {
        write_file(
            &root.join(folder).join("suite-state.db"),
            b"an earlier copy",
        );
    }
    old_state_db(&env, &env.env.suite_state_db(), SUITE_MIGRATIONS, 8);

    StateRegistry::open(&env.env, no_fatal())
        .expect("migrate")
        .close();
    let folders: Vec<String> = pre_migration_copies(&env)
        .into_iter()
        .map(|(folder, _)| folder)
        .collect();
    assert!(!folders.contains(&old), "{folders:?}");
    assert!(folders.contains(&young), "{folders:?}");
    assert!(
        folders.contains(&"20000101 notes".to_string()),
        "{folders:?}"
    );
    assert_eq!(folders.len(), 3, "the new copy too: {folders:?}");
}

/// Suite migration 12 and workspace migration 9 (`CONFIRM_FACTS`, P4b-R9, P4b-R33): a
/// confirmation row written before them reads back with no files, no facts and no facts hash,
/// and its approval still runs (no hash, no facts check).
#[tokio::test] // spec: CORE-004, CORE-091, APP-115
async fn old_confirmation_rows_read_after_the_migration() {
    use lil_core::confirm::{
        AgentConfirm, Confirm, ListState, McpConfirmation, NoNotificationPath, UiPresence,
    };
    use lil_core::tools::{AssetServices, Dispatcher, PipelineHooks, TestGates, core_registry};
    use lil_platform::{Clock, IdSource};
    use lil_protocol::{Cover, Outcome, PendingConfirmation, ToolOutput};
    use serde_json::json;

    let env = TestEnv::new();
    let clock = FakeClock::new();
    let now = i64::try_from(
        clock
            .utc_now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
    .unwrap();
    let insert_row = |db: &Connection, id: &str, scope: &str| {
        db.execute(
            "INSERT INTO confirmations (id, scope, idem_key, tool, args_hash, arguments,
                 caller_kind, covers, state, confirmed_via, created_utc, expires_utc,
                 answered_utc, session_id)
             VALUES (?1, ?2, 'k-old', 'test.destructive', ?3, '{}', 'cli', '[\"confirm\"]',
                 'approved', 'app', ?4, ?4 + 1800, ?4, 's_cli')",
            rusqlite::params![
                id,
                scope,
                lil_protocol::args_hash(&json!({"name": "test.destructive", "arguments": {}})),
                now
            ],
        )
        .expect("an old confirmation row");
    };

    // A suite database at 11 holding an approved confirmation and its call's stored
    // `pending_confirmation`.
    let suite = env.env.suite_state_db();
    env.write_state_db_version(&suite, 11, true);
    let db = Connection::open(&suite).expect("open the old database");
    for m in &SUITE_MIGRATIONS[..11] {
        db.execute_batch(m).expect("an earlier migration");
    }
    insert_row(&db, "cf_00000000000000a1", "cli|none");
    let stored = Outcome::<ToolOutput>::PendingConfirmation(PendingConfirmation {
        confirmation_id: "cf_00000000000000a1".into(),
        retry_token: "k-old".into(),
        expires_at: lil_schema::time::rfc3339(now + 1800),
        covers: vec![Cover::Confirm],
    });
    db.execute(
        "INSERT INTO idempotency (scope, key, args_hash, state, outcome, created_utc)
         VALUES ('cli|none', 'k-old', ?1, 'done', ?2, ?3)",
        rusqlite::params![
            lil_protocol::args_hash(&json!({"name": "test.destructive", "arguments": {}})),
            serde_json::to_string(&stored).unwrap(),
            now
        ],
    )
    .expect("the stored outcome");
    db.close().expect("close");

    // A workspace database at 8 with one too: it migrates to the newest (9 added the three
    // columns, NULL here; 10 the inbox's seen files; 11 the one-time passes; 12 the
    // idempotency rows' finish time).
    let ws_db = env.root().join("ws-local").join("state.db");
    env.write_state_db_version(&ws_db, 8, true);
    let db = Connection::open(&ws_db).expect("open the old workspace database");
    for m in &WORKSPACE_MIGRATIONS[..8] {
        db.execute_batch(m).expect("an earlier migration");
    }
    insert_row(&db, "cf_00000000000000b1", "cli|ws1");
    db.close().expect("close");
    let migrated = StateDb::open(&ws_db, StateScope::Workspace, no_fatal()).expect("migrate");
    assert_eq!(migrated.schema_version(), 12);
    assert_eq!(lil_schema::WORKSPACE_STATE_SCHEMA, 12);
    migrated.close();
    let nulls: (Option<String>, Option<String>, Option<String>) = read_only(&ws_db)
        .query_row(
            "SELECT facts, facts_sha256, files FROM confirmations",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(nulls, (None, None, None));

    // The suite one, through the core: the row reads, and the retry with its key runs.
    let states = Arc::new(StateRegistry::open(&env.env, no_fatal()).expect("migrate"));
    assert_eq!(states.suite().schema_version(), 17);
    let dyn_clock: Arc<dyn Clock> = clock.clone();
    let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
    let events = Arc::new(lil_core::events::EventBus::new(dyn_clock.clone()));
    let probe: Arc<dyn lil_platform::fs::Probe> = Arc::new(lil_platform::fs::SystemProbe);
    let hub = lil_core::workspace::WorkspaceHub::new(
        env.env.clone(),
        states.clone(),
        events.clone(),
        dyn_clock.clone(),
        ids.clone(),
        lil_core::store::FailPoints::none(),
        probe.clone(),
        lil_core::watch::WatchConfig::default(),
    );
    let reg = core_registry(
        true,
        &Arc::new(TestGates::new()),
        &states,
        &hub,
        &env.env,
        &probe,
        Arc::default(),
        &AssetServices::unwired(),
    );
    let confirm = Confirm::new(
        states.clone(),
        events.clone(),
        dyn_clock.clone(),
        ids.clone(),
        UiPresence::new(),
        Arc::new(NoNotificationPath),
        Duration::from_secs(1800),
        McpConfirmation::Core,
        lil_core::store::FailPoints::none(),
    );
    let history = confirm.list(ListState::History, 10).await.expect("list");
    assert_eq!(history.len(), 1);
    let row = &history[0];
    assert_eq!(row.id, "cf_00000000000000a1");
    assert_eq!(
        (&row.files, &row.facts, &row.facts_sha256),
        (&None, &None, &None)
    );
    let view = serde_json::to_value(row.view()).unwrap();
    assert!(
        view.get("files").is_none() && view.get("facts").is_none(),
        "{view}"
    );
    let dispatcher = Dispatcher::new(
        reg,
        PipelineHooks {
            confirm: AgentConfirm::new(confirm.clone()),
            ..PipelineHooks::plan2()
        },
        states.clone(),
        events,
        hub,
        ids,
        dyn_clock.clone(),
        lil_core::Lifecycle::new(dyn_clock, lil_core::lifecycle::IDLE_EXIT_AFTER),
    );
    let cli = Arc::new(lil_core::session::Session {
        id: "s_cli".into(),
        caller: lil_protocol::CallerKind::Cli,
        non_interactive: false,
        workspace: None,
        capabilities: Vec::new(),
        client_pid: 1,
        profile_id: None,
    });
    let retry = lil_protocol::ToolCallParams {
        name: "test.destructive".into(),
        arguments: serde_json::Map::new(),
        idempotency_key: Some("k-old".into()),
        trace_id: None,
    };
    let ran = dispatcher.call(cli, retry).await;
    match ran {
        Outcome::Ok(out) => assert_eq!(out.structured["count"], 1),
        other => panic!("the old approval didn't run: {other:?}"),
    }
}
