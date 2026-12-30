//! The core's SQLite databases (CORE-004, CORE-005, QA-012, QA-062): the suite `state.db` at
//! `Env::local_dir()\state.db` and one per workspace at `Env::workspace_local_dir(ws)\state.db`.
//!
//! **One actor per database.** Each [`StateDb`] owns a single `rusqlite::Connection` on its
//! own named thread (`lil-state-suite`, `lil-state-ws-<id>`); callers send it jobs and await the
//! replies. If the actor panics, `on_fatal("state")` is called once and every queued and later
//! call returns [`StateError::ActorGone`].
//!
//! **Bounded queue.** At most [`STATE_QUEUE`] jobs wait for an actor. A caller that finds the
//! queue full awaits room (an async wait, never a blocked tokio worker); the actor takes jobs
//! with `blocking_recv` on its own thread. The actor never waits for the runtime, so a full
//! queue always drains, and [`StateDb::close`] (which waits for the queued jobs) always ends.
//!
//! **Check before write.** An existing file with a hot rollback journal beside it (a crash
//! mid-write) is refused before SQLite sees it ([`StateError::HotJournal`]): any open would roll
//! the journal back. Otherwise the file is first opened read-only, `immutable=1` when there is
//! no `-wal` file and no other core can be writing it (never for a read-only workspace open,
//! whose lock holder may be live), so a file that is then refused never gets fresh `-wal` and
//! `-shm` files:
//! `PRAGMA quick_check` must say `ok` and `PRAGMA user_version` must not exceed the migrations
//! this build knows.
//! Only then is it opened read-write (WAL, `synchronous=FULL`, `busy_timeout=5000`,
//! `foreign_keys=ON`) and migrated, each migration in its own `BEGIN IMMEDIATE`. A newer or
//! damaged file is never modified, and `lil-core` never deletes, renames or truncates a
//! `state.db` (owner decision 5).
//!
//! **The copy before a migration** (OPS-082, OPS-083). When the core opens an existing
//! `state.db` through [`StateRegistry`] (the suite's, or a workspace's read-write) and a
//! migration is pending, it first copies the file with `VACUUM INTO` to
//! `Env::pre_migration_dir()\<utc>\` (`suite-state.db`, or `workspace-<id>-state.db`), then
//! removes the `<utc>` folders there older than 90 days. If the copy fails, no migration runs
//! and the open fails with the reason. Nothing is copied when nothing is pending, nor for a new
//! file, which holds nothing yet.
//!
//! **Parked for a backup** (ARCH-084, OPS-074). A backup's stage parks an actor
//! ([`StateDb::park`]): after the jobs queued before it, the actor runs only the copies it is
//! given ([`Parked::vacuum_into`]: `VACUUM INTO` on its own connection, then
//! `PRAGMA integrity_check` on the copy), and every other job waits in its queue until the
//! [`Parked`] is dropped.
//!
//! **Stale rows.** On a read-write open, `running` idempotency rows (calls that died with an
//! earlier core) are deleted. For the suite database that is safe: it is per channel, and only
//! the core that owns the channel's pipe opens it (startup order: pipe, log, state). A
//! workspace database on another volume than the local folder,
//! `<vol>:\.lilith-local\<hash>\state.db`, is not per channel: the cores of every channel
//! that open that workspace share it (ARCH-097). So a workspace database is opened read-write
//! (and its rows released) only by the core that holds the workspace's ARCH-028 `core.lock`
//! ([`Access::ReadWrite`]); every other core opens it [`Access::ReadOnly`]: a read-only
//! connection that never migrates the file or releases a row. When there is no `state.db` on
//! disk yet (another channel's local folder), a read-only open gets an in-memory database with
//! the migrations applied, and nothing is created on disk.
//! A workspace database also empties its `hold_markers` on that open (APP-104: holds live in
//! memory, so none outlives its core).
//! `done` rows older than 30 days are pruned by `idem_begin`, against the caller's `now`: the
//! same clock that stamped the rows. A key whose outcome was stored 7 days ago or more (by
//! `finished_utc`, else `created_utc`) is expired there too, unless that outcome is a
//! `pending_confirmation` (CORE-016).
//!
//! **Workspace databases** are opened on first use, on a blocking thread
//! (`spawn_blocking`), each behind its own once-cell: opening one workspace's database never
//! holds up calls for another. An open whose thread starts after [`StateRegistry::close`] is
//! refused before it touches the file, and `close` waits for the opens already past that check.

mod migrations;

pub use migrations::{SUITE_MIGRATIONS, WORKSPACE_MIGRATIONS};

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::thread::JoinHandle;
use std::time::Duration;

use lil_platform::Env;
use lil_platform::{sqlite_files, timing};
use lil_protocol::codes;
use rusqlite::{
    Connection, ErrorCode, OpenFlags, OptionalExtension as _, TransactionBehavior, params,
};
use tokio::sync::{OnceCell, mpsc, oneshot};

use crate::events::{CORE_PROCESS, DiagnosticsSink, Op, PlaceComponent, panics};
use crate::store::fsops;
use crate::store::paths::path_key;
pub use crate::store::{Access, Pending};
use crate::store::{RowsFuture, StoreRows};

/// Called once when a database actor dies, with `"state"`.
pub type OnFatal = Arc<dyn Fn(&str) + Send + Sync>;

/// The jobs that may wait for one database actor; a caller past it awaits room.
pub const STATE_QUEUE: usize = 1024;

/// The [`StateDb::path`] of an in-memory database.
pub const IN_MEMORY: &str = ":memory:";

/// `PRAGMA busy_timeout`.
const BUSY_TIMEOUT: Duration = Duration::from_millis(5000);
/// How long a copy before a migration is kept (OPS-082).
const PRE_MIGRATION_KEPT_SECS: i64 = 90 * 24 * 60 * 60;
/// `done` idempotency rows older than this are pruned by `idem_begin`.
const DONE_KEPT_SECS: i64 = 30 * 24 * 60 * 60;
/// A finished key (its outcome stored, not a `pending_confirmation`) expires this long after
/// it finished (CORE-016).
const FINISHED_KEY_SECS: i64 = 7 * 24 * 60 * 60;

/// Which kind of database: it decides the migrations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateScope {
    Suite,
    Workspace,
}

impl StateScope {
    fn migrations(self) -> &'static [&'static str] {
        match self {
            StateScope::Suite => SUITE_MIGRATIONS,
            StateScope::Workspace => WORKSPACE_MIGRATIONS,
        }
    }

    fn thread_name(self) -> &'static str {
        match self {
            StateScope::Suite => "lil-state-suite",
            StateScope::Workspace => "lil-state-ws",
        }
    }
}

/// Why a database could not be opened or used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateError {
    /// `user_version` is greater than the migrations this build knows (QA-062).
    TooNew { found: i64, known: i64 },
    /// SQLite reports the file damaged or not a database.
    Corrupt(String),
    /// A hot rollback journal (`<file>-journal`, non-empty and not finished) lies beside the
    /// file: a crash mid-write. Nothing was opened, so nothing was changed; only a read-write
    /// open, which rolls the journal back, would change the file (`lil doctor` offers it).
    HotJournal,
    /// Anything else.
    Io(String),
    /// The database's actor has stopped (it panicked).
    ActorGone,
}

impl StateError {
    /// The error's kind, for a log line: never its text, which may name a path or be SQLite's
    /// own (OPS-103).
    pub fn kind(&self) -> &'static str {
        match self {
            StateError::TooNew { .. } => "too_new",
            StateError::Corrupt(_) => "corrupt",
            StateError::HotJournal => "hot_journal",
            StateError::Io(_) => "io",
            StateError::ActorGone => "actor_gone",
        }
    }
}

impl std::fmt::Display for StateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StateError::TooNew { found, known } => write!(
                f,
                "the database is from a newer version (schema {found}; this build knows {known})"
            ),
            StateError::Corrupt(why) => write!(f, "the database is damaged: {why}"),
            StateError::HotJournal => f.write_str(
                "the database was left mid-write by a crash (a hot rollback journal lies beside \
                 it); nothing was changed",
            ),
            StateError::Io(why) => f.write_str(why),
            StateError::ActorGone => f.write_str("the database actor has stopped"),
        }
    }
}

impl std::error::Error for StateError {}

/// SQLite's damage codes become [`StateError::Corrupt`], anything else [`StateError::Io`].
fn sql_error(e: &rusqlite::Error) -> StateError {
    match e.sqlite_error_code() {
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => {
            StateError::Corrupt(e.to_string())
        }
        _ => StateError::Io(e.to_string()),
    }
}

/// The prune of `idem_begin`: `done` rows created before `?1`. Migration 2's
/// `idempotency_prune` index serves it.
pub const PRUNE_DONE_SQL: &str =
    "DELETE FROM idempotency WHERE state = 'done' AND created_utc < ?1";

/// The confirmations' part of that prune: answered, expired and cancelled confirmations
/// created before `?1` (the `confirmations_state` index serves it).
pub const PRUNE_CONFIRMATIONS_SQL: &str =
    "DELETE FROM confirmations WHERE state <> 'pending' AND created_utc < ?1";

/// A resolved workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceRef {
    /// 16 lowercase hex: the hash of the canonical path.
    pub id: String,
    /// The canonical path, without a `\\?\` prefix.
    pub path: PathBuf,
}

/// The store's rows in a workspace `state.db` (the store defines the trait, so it names no
/// `state` type: CORE-010).
impl StoreRows for StateDb {
    fn pending<'a>(&'a self, path: &'a str) -> RowsFuture<'a, Option<Pending>> {
        Box::pin(async move {
            StateDb::pending(self, path)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn pendings(&self) -> RowsFuture<'_, Vec<Pending>> {
        Box::pin(async move { StateDb::pendings(self).await.map_err(|e| e.to_string()) })
    }

    fn set_pending<'a>(&'a self, p: &'a Pending) -> RowsFuture<'a, ()> {
        Box::pin(async move {
            StateDb::set_pending(self, p)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn finish_pending<'a>(
        &'a self,
        path: &'a str,
        generated: Option<(&'a str, i64)>,
    ) -> RowsFuture<'a, ()> {
        Box::pin(async move {
            StateDb::finish_pending(self, path, generated)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn generated<'a>(&'a self, path: &'a str) -> RowsFuture<'a, Option<String>> {
        Box::pin(async move {
            StateDb::generated(self, path)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn set_generated<'a>(&'a self, path: &'a str, sha256: &'a str, utc: i64) -> RowsFuture<'a, ()> {
        Box::pin(async move {
            StateDb::set_generated(self, path, sha256, utc)
                .await
                .map_err(|e| e.to_string())
        })
    }
}

/// A row of `hold_markers` (APP-104): `doc_id` was held by `holder` since `since_utc`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoldMarker {
    pub doc_id: String,
    pub path: String,
    /// The app (`ui:<app>`) or `core`.
    pub holder: String,
    pub since_utc: i64,
    /// Tells this hold's row from a later hold's on the same document.
    pub token: u64,
}

fn pending_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Pending> {
    Ok(Pending {
        path: r.get(0)?,
        old_sha256: r.get(1)?,
        new_sha256: r.get(2)?,
        started_utc: r.get(3)?,
    })
}

/// What `idem_begin` found (CORE-016).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdemBegin {
    /// No row: one in state `running` was inserted; run the call.
    Fresh,
    /// The same arguments finished before: the stored outcome JSON.
    Replay(String),
    /// The same arguments are running now.
    InProgress,
    /// The key was used with other arguments.
    Conflict,
}

/// Where the copy before a migration goes (OPS-082): `<root>\<utc>\<file>`.
#[derive(Debug, Clone)]
struct PreMigration {
    /// `Env::pre_migration_dir()`.
    root: PathBuf,
    /// The copy's file name, distinct per database.
    file: String,
}

impl PreMigration {
    fn suite(env: &Env) -> PreMigration {
        PreMigration {
            root: env.pre_migration_dir(),
            file: "suite-state.db".to_string(),
        }
    }

    fn workspace(env: &Env, id: &str) -> PreMigration {
        PreMigration {
            root: env.pre_migration_dir(),
            file: format!("workspace-{id}-state.db"),
        }
    }
}

/// The connection's settings, read through the actor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateDiagnostics {
    /// `PRAGMA journal_mode`, lowercase.
    pub journal_mode: String,
    /// `PRAGMA synchronous`: 2 is FULL.
    pub synchronous: i64,
    pub busy_timeout_ms: i64,
    pub user_version: i64,
    /// The connection can't write (`sqlite3_db_readonly`): a read-only workspace open.
    pub read_only: bool,
}

type Job = Box<dyn FnOnce(&mut Connection) + Send>;

/// One `state.db`: a handle to its actor thread. [`StateDb::close`], or dropping it, stops
/// the actor and closes the connection.
pub struct StateDb {
    path: PathBuf,
    schema_version: i64,
    /// `None` once closed.
    jobs: Mutex<Option<mpsc::Sender<Job>>>,
    actor: Mutex<Option<JoinHandle<()>>>,
}

impl std::fmt::Debug for StateDb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StateDb")
            .field("path", &self.path)
            .field("schema_version", &self.schema_version)
            .finish_non_exhaustive()
    }
}

impl StateDb {
    /// Opens (creating it and its folder if needed), checks and migrates the database at
    /// `path`, then starts its actor. A newer or damaged existing file is left as it is. It
    /// takes no copy before a migration: the core's opens go through [`StateRegistry`], which
    /// does (OPS-082).
    ///
    /// # Errors
    /// [`StateError::TooNew`], [`StateError::Corrupt`], or [`StateError::Io`] for anything
    /// else (the folder cannot be created, the file cannot be opened, ...).
    pub fn open(path: &Path, scope: StateScope, on_fatal: OnFatal) -> Result<StateDb, StateError> {
        StateDb::open_named(
            path,
            scope,
            scope.thread_name().to_string(),
            None,
            on_fatal,
            &DiagnosticsSink::unrouted(),
        )
    }

    /// With `copy`, an existing file with a migration pending is first copied there (OPS-082);
    /// a copy that fails stops the open before any migration (OPS-083). A background failure
    /// (an old copy that can't be pruned, the actor's panic) is reported to `diagnostics`.
    fn open_named(
        path: &Path,
        scope: StateScope,
        thread_name: String,
        copy: Option<&PreMigration>,
        on_fatal: OnFatal,
        diagnostics: &DiagnosticsSink,
    ) -> Result<StateDb, StateError> {
        let migrations = scope.migrations();
        let known = i64::try_from(migrations.len()).expect("a handful of migrations");
        if let Some(parent) = path.parent() {
            fsops::ensure_dir(parent)
                .map_err(|e| StateError::Io(format!("cannot create {}: {e}", parent.display())))?;
        }
        let exists = path
            .try_exists()
            .map_err(|e| StateError::Io(format!("cannot look at {}: {e}", path.display())))?;
        let mut found = None;
        if exists {
            refuse_hot_journal(path)?;
            // Only this core may write the file (the suite's pipe owner, or the holder of the
            // workspace's `core.lock`), so no writer is live: `immutable=1` is safe here.
            found = Some(check_existing(path, known, Quiet::Yes)?);
        }
        let mut conn = open_read_write(path)?;
        if let (Some(copy), Some(version)) = (copy, found)
            && version < known
        {
            copy_before_migration(&conn, path, copy, now_secs(), diagnostics)?;
        }
        let schema_version = migrate(&mut conn, migrations).map_err(Migrate::into_state)?;
        release_running(&mut conn, scope).map_err(|e| sql_error(&e))?;
        StateDb::start(
            conn,
            path.to_path_buf(),
            schema_version,
            thread_name,
            on_fatal,
            diagnostics,
        )
    }

    /// Opens the database at `path` for a core that doesn't hold the workspace's `core.lock`
    /// (ARCH-028): an existing file is checked as [`StateDb::open`] checks it, then opened with
    /// a read-only connection. It is never migrated and no row is released. With no file (or
    /// one at an older schema, which only the lock holder may migrate) an in-memory database
    /// with the migrations applied stands in, and nothing is created on disk.
    ///
    /// # Errors
    /// [`StateError::TooNew`], [`StateError::Corrupt`] or [`StateError::Io`], as for
    /// [`StateDb::open`].
    pub fn open_read_only(
        path: &Path,
        scope: StateScope,
        on_fatal: OnFatal,
    ) -> Result<StateDb, StateError> {
        StateDb::open_read_only_named(
            path,
            scope,
            scope.thread_name().to_string(),
            on_fatal,
            &DiagnosticsSink::unrouted(),
        )
    }

    fn open_read_only_named(
        path: &Path,
        scope: StateScope,
        thread_name: String,
        on_fatal: OnFatal,
        diagnostics: &DiagnosticsSink,
    ) -> Result<StateDb, StateError> {
        let migrations = scope.migrations();
        let known = i64::try_from(migrations.len()).expect("a handful of migrations");
        let exists = path
            .try_exists()
            .map_err(|e| StateError::Io(format!("cannot look at {}: {e}", path.display())))?;
        if !exists {
            tracing::info!(path = %path.display(), "no state.db for a read-only workspace; an in-memory one stands in");
            return StateDb::open_in_memory(scope, thread_name, on_fatal, diagnostics);
        }
        refuse_hot_journal(path)?;
        // Another core holds `core.lock` and may be writing right now: `immutable=1` would read
        // a torn view, so this check is a plain read-only open.
        check_existing(path, known, Quiet::No)?;
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| sql_error(&e))?;
        conn.busy_timeout(BUSY_TIMEOUT).map_err(|e| sql_error(&e))?;
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(|e| sql_error(&e))?;
        if version < known {
            tracing::info!(
                path = %path.display(),
                version,
                known,
                "a read-only core can't migrate this state.db; an in-memory one stands in"
            );
            drop(conn);
            return StateDb::open_in_memory(scope, thread_name, on_fatal, diagnostics);
        }
        StateDb::start(
            conn,
            path.to_path_buf(),
            version,
            thread_name,
            on_fatal,
            diagnostics,
        )
    }

    /// An in-memory database with `scope`'s migrations applied; its [`StateDb::path`] is
    /// [`IN_MEMORY`].
    fn open_in_memory(
        scope: StateScope,
        thread_name: String,
        on_fatal: OnFatal,
        diagnostics: &DiagnosticsSink,
    ) -> Result<StateDb, StateError> {
        let mut conn = Connection::open_in_memory().map_err(|e| sql_error(&e))?;
        let schema_version = migrate(&mut conn, scope.migrations()).map_err(Migrate::into_state)?;
        StateDb::start(
            conn,
            PathBuf::from(IN_MEMORY),
            schema_version,
            thread_name,
            on_fatal,
            diagnostics,
        )
    }

    /// Starts the actor that owns `conn`.
    fn start(
        conn: Connection,
        path: PathBuf,
        schema_version: i64,
        thread_name: String,
        on_fatal: OnFatal,
        diagnostics: &DiagnosticsSink,
    ) -> Result<StateDb, StateError> {
        let (jobs, mut inbox) = mpsc::channel::<Job>(STATE_QUEUE);
        let diagnostics = diagnostics.clone();
        let actor = std::thread::Builder::new()
            .name(thread_name)
            .spawn(move || run_actor(conn, &mut inbox, &on_fatal, &diagnostics))
            .map_err(|e| StateError::Io(format!("cannot start the database actor: {e}")))?;
        Ok(StateDb {
            path,
            schema_version,
            jobs: Mutex::new(Some(jobs)),
            actor: Mutex::new(Some(actor)),
        })
    }

    /// Stops the actor once the jobs already queued have run, and waits for it to close the
    /// connection (a blocking call). A call already waiting for room in a full queue still
    /// gets its job in and run; every later call returns [`StateError::ActorGone`]. Closing
    /// again does nothing.
    pub fn close(&self) {
        drop(lock(&self.jobs).take());
        let actor = lock(&self.actor).take();
        if let Some(actor) = actor
            && actor.thread().id() != std::thread::current().id()
        {
            let _ = actor.join();
        }
    }

    /// Whether [`StateDb::close`] has run.
    pub fn is_closed(&self) -> bool {
        lock(&self.jobs).is_none()
    }

    /// The database file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `user_version` after the migrations ran: the number of migrations applied.
    pub fn schema_version(&self) -> i64 {
        self.schema_version
    }

    /// The connection's journal mode, synchronous level, busy timeout and `user_version`.
    pub async fn diagnostics(&self) -> Result<StateDiagnostics, StateError> {
        self.call(|conn| {
            let read = || -> rusqlite::Result<StateDiagnostics> {
                let journal_mode: String =
                    conn.pragma_query_value(None, "journal_mode", |r| r.get(0))?;
                Ok(StateDiagnostics {
                    journal_mode: journal_mode.to_ascii_lowercase(),
                    synchronous: conn.pragma_query_value(None, "synchronous", |r| r.get(0))?,
                    busy_timeout_ms: conn.pragma_query_value(None, "busy_timeout", |r| r.get(0))?,
                    user_version: conn.pragma_query_value(None, "user_version", |r| r.get(0))?,
                    read_only: conn.is_readonly(rusqlite::MAIN_DB)?,
                })
            };
            read().map_err(|e| sql_error(&e))
        })
        .await
    }

    /// Looks up `(scope_key, key)`: no row → a `running` row is inserted ([`IdemBegin::Fresh`]);
    /// the same `args_hash` and `done` → [`IdemBegin::Replay`]; the same hash and `running` →
    /// [`IdemBegin::InProgress`]; another hash → [`IdemBegin::Conflict`]. A `done` row whose
    /// outcome was stored 7 days or more before `now_utc_secs`, and isn't a
    /// `pending_confirmation`, has expired (CORE-016): it is replaced as if there were none.
    ///
    /// First, in the same transaction, `done` rows created more than 30 days before
    /// `now_utc_secs` are pruned, so rows and pruning use the caller's clock, and so are the
    /// confirmations of that age that are no longer pending (their history).
    pub async fn idem_begin(
        &self,
        scope_key: &str,
        key: &str,
        args_hash: &str,
        now_utc_secs: i64,
    ) -> Result<IdemBegin, StateError> {
        let (scope_key, key, args_hash) = (
            scope_key.to_string(),
            key.to_string(),
            args_hash.to_string(),
        );
        self.call(move |conn| {
            idem_begin(conn, &scope_key, &key, &args_hash, now_utc_secs).map_err(|e| sql_error(&e))
        })
        .await
    }

    /// Ends the `running` row `(scope_key, key)`: `Some((outcome, now_utc_secs))` stores it as
    /// `done`, finished at that time (the caller's clock); `None` deletes the row, so the key
    /// can be used again. A row that is not `running` is left as
    /// it is, and the call is [`StateError::Io`] ("no idempotency row …"), logged: the claim it
    /// ends was lost (another core released it), so the outcome was not stored.
    pub async fn idem_finish(
        &self,
        scope_key: &str,
        key: &str,
        outcome: Option<(String, i64)>,
    ) -> Result<(), StateError> {
        let (scope_key, key) = (scope_key.to_string(), key.to_string());
        self.call(move |conn| {
            let changed = match outcome {
                Some((outcome, finished_utc)) => conn.execute(
                    "UPDATE idempotency SET state = 'done', outcome = ?3, finished_utc = ?4
                     WHERE scope = ?1 AND key = ?2 AND state = 'running'",
                    params![scope_key, key, outcome, finished_utc],
                ),
                None => conn.execute(
                    "DELETE FROM idempotency
                     WHERE scope = ?1 AND key = ?2 AND state = 'running'",
                    params![scope_key, key],
                ),
            };
            match changed.map_err(|e| sql_error(&e))? {
                0 => {
                    tracing::error!(answered = true, scope = %scope_key, key = %key, "no running idempotency row to finish");
                    Err(StateError::Io(format!(
                        "no idempotency row ({scope_key}, {key}) is running, so its outcome was \
                         not recorded"
                    )))
                }
                _ => Ok(()),
            }
        })
        .await
    }

    /// Removes the row `(scope_key, key)`, `running` or `done`: its call's tool undid what it
    /// did, so no replay may answer with it, and a retry with the key runs as a new call. No
    /// such row is no error.
    pub async fn idem_forget(&self, scope_key: &str, key: &str) -> Result<(), StateError> {
        let (scope_key, key) = (scope_key.to_string(), key.to_string());
        self.call(move |conn| {
            conn.execute(
                "DELETE FROM idempotency WHERE scope = ?1 AND key = ?2",
                params![scope_key, key],
            )
            .map(|_| ())
            .map_err(|e| sql_error(&e))
        })
        .await
    }

    /// Takes the `done` row `(scope_key, key)` back for another run (CORE-091, Appendix F: a
    /// retry with the token of an answered confirmation): when its arguments hash is
    /// `args_hash` and its stored outcome is a `pending_confirmation`, the row becomes
    /// `running` again, with no outcome, and this returns `true`. Anything else (no such row,
    /// another hash, a row already taken back by a concurrent retry, any other outcome) changes
    /// nothing and returns `false`. One statement, so of two concurrent retries exactly one
    /// gets the row. The caller then finishes it like a fresh claim (`idem_finish`).
    pub async fn idem_reclaim(
        &self,
        scope_key: &str,
        key: &str,
        args_hash: &str,
    ) -> Result<bool, StateError> {
        let (scope_key, key, args_hash) = (
            scope_key.to_string(),
            key.to_string(),
            args_hash.to_string(),
        );
        self.call(move |conn| {
            conn.execute(
                "UPDATE idempotency SET state = 'running', outcome = NULL
                 WHERE scope = ?1 AND key = ?2 AND args_hash = ?3 AND state = 'done'
                   AND json_valid(outcome)
                   AND json_extract(outcome, '$.status') = 'pending_confirmation'",
                params![scope_key, key, args_hash],
            )
            .map(|changed| changed == 1)
            .map_err(|e| sql_error(&e))
        })
        .await
    }

    /// The last hash the store wrote to `path` (workspace databases; ARCH-078).
    pub async fn generated(&self, path: &str) -> Result<Option<String>, StateError> {
        let path = path.to_string();
        self.call(move |conn| {
            conn.query_row(
                "SELECT sha256 FROM generated WHERE key = ?1",
                params![path_key(&path)],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| sql_error(&e))
        })
        .await
    }

    /// Records `sha256` as the last hash the store wrote to `path`, at `utc` (Unix seconds).
    pub async fn set_generated(
        &self,
        path: &str,
        sha256: &str,
        utc: i64,
    ) -> Result<(), StateError> {
        let (path, sha256) = (path.to_string(), sha256.to_string());
        self.call(move |conn| {
            conn.execute(
                "INSERT INTO generated (key, path, sha256, written_utc) VALUES (?4, ?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET path = ?1, sha256 = ?2, written_utc = ?3",
                params![path, sha256, utc, path_key(&path)],
            )
            .map(drop)
            .map_err(|e| sql_error(&e))
        })
        .await
    }

    /// Whether the one-time pass `name` has finished in this workspace (workspace databases;
    /// table `done_once`).
    pub async fn done_once(&self, name: &str) -> Result<bool, StateError> {
        let name = name.to_string();
        self.call(move |conn| {
            conn.query_row(
                "SELECT 1 FROM done_once WHERE name = ?1",
                params![name],
                |_| Ok(()),
            )
            .optional()
            .map(|row| row.is_some())
            .map_err(|e| sql_error(&e))
        })
        .await
    }

    /// Records that the one-time pass `name` finished, at `utc` (Unix seconds); a pass already
    /// recorded keeps its first time.
    pub async fn set_done_once(&self, name: &str, utc: i64) -> Result<(), StateError> {
        let name = name.to_string();
        self.call(move |conn| {
            conn.execute(
                "INSERT INTO done_once (name, done_utc) VALUES (?1, ?2)
                 ON CONFLICT(name) DO NOTHING",
                params![name, utc],
            )
            .map(drop)
            .map_err(|e| sql_error(&e))
        })
        .await
    }

    /// Records (or replaces) the pending replace of `p.path` (write step 5).
    pub async fn set_pending(&self, p: &Pending) -> Result<(), StateError> {
        let p = p.clone();
        self.call(move |conn| {
            conn.execute(
                "INSERT INTO generated_pending (key, path, old_sha256, new_sha256, started_utc)
                 VALUES (?5, ?1, ?2, ?3, ?4)
                 ON CONFLICT(key) DO UPDATE SET path = ?1, old_sha256 = ?2, new_sha256 = ?3,
                     started_utc = ?4",
                params![
                    p.path,
                    p.old_sha256,
                    p.new_sha256,
                    p.started_utc,
                    path_key(&p.path)
                ],
            )
            .map(drop)
            .map_err(|e| sql_error(&e))
        })
        .await
    }

    /// The pending replace of `path`, if one is recorded.
    pub async fn pending(&self, path: &str) -> Result<Option<Pending>, StateError> {
        let path = path.to_string();
        self.call(move |conn| {
            conn.query_row(
                "SELECT path, old_sha256, new_sha256, started_utc FROM generated_pending
                 WHERE key = ?1",
                params![path_key(&path)],
                pending_row,
            )
            .optional()
            .map_err(|e| sql_error(&e))
        })
        .await
    }

    /// Every pending replace, by path.
    pub async fn pendings(&self) -> Result<Vec<Pending>, StateError> {
        self.call(|conn| {
            let read = || -> rusqlite::Result<Vec<Pending>> {
                conn.prepare(
                    "SELECT path, old_sha256, new_sha256, started_utc FROM generated_pending
                     ORDER BY path",
                )?
                .query_map([], pending_row)?
                .collect()
            };
            read().map_err(|e| sql_error(&e))
        })
        .await
    }

    /// Write step 8, in one transaction: clears the pending row of `path` and, when
    /// `generated` is given, records `(sha256, utc)` as its last generated hash.
    pub async fn finish_pending(
        &self,
        path: &str,
        generated: Option<(&str, i64)>,
    ) -> Result<(), StateError> {
        let path = path.to_string();
        let generated = generated.map(|(sha, utc)| (sha.to_string(), utc));
        self.call(move |conn| {
            let run = || -> rusqlite::Result<()> {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let key = path_key(&path);
                tx.execute("DELETE FROM generated_pending WHERE key = ?1", params![key])?;
                if let Some((sha, utc)) = generated {
                    tx.execute(
                        "INSERT INTO generated (key, path, sha256, written_utc)
                         VALUES (?4, ?1, ?2, ?3)
                         ON CONFLICT(key) DO UPDATE SET path = ?1, sha256 = ?2, written_utc = ?3",
                        params![path, sha, utc, key],
                    )?;
                }
                tx.commit()
            };
            run().map_err(|e| sql_error(&e))
        })
        .await
    }

    /// Records that `m.doc_id` is held (replacing an earlier marker of the document).
    pub async fn set_hold_marker(&self, m: &HoldMarker) -> Result<(), StateError> {
        let m = m.clone();
        self.call(move |conn| {
            conn.execute(
                "INSERT OR REPLACE INTO hold_markers (doc_id, path, holder, since_utc, token)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    m.doc_id,
                    m.path,
                    m.holder,
                    m.since_utc,
                    i64::try_from(m.token).unwrap_or(i64::MAX)
                ],
            )
            .map(drop)
            .map_err(|e| sql_error(&e))
        })
        .await
    }

    /// Removes the marker of `doc_id` if it is hold `token`'s: the marker of a later hold on
    /// the same document stays.
    pub async fn clear_hold_marker(&self, doc_id: &str, token: u64) -> Result<(), StateError> {
        let doc_id = doc_id.to_string();
        let token = i64::try_from(token).unwrap_or(i64::MAX);
        self.call(move |conn| {
            conn.execute(
                "DELETE FROM hold_markers WHERE doc_id = ?1 AND token = ?2",
                params![doc_id, token],
            )
            .map(drop)
            .map_err(|e| sql_error(&e))
        })
        .await
    }

    /// Every hold marker, by document id.
    pub async fn hold_markers(&self) -> Result<Vec<HoldMarker>, StateError> {
        self.call(|conn| {
            let read = || -> rusqlite::Result<Vec<HoldMarker>> {
                conn.prepare(
                    "SELECT doc_id, path, holder, since_utc, token FROM hold_markers ORDER BY doc_id",
                )?
                .query_map([], |r| {
                    Ok(HoldMarker {
                        doc_id: r.get(0)?,
                        path: r.get(1)?,
                        holder: r.get(2)?,
                        since_utc: r.get(3)?,
                        token: u64::try_from(r.get::<_, i64>(4)?).unwrap_or_default(),
                    })
                })?
                .collect()
            };
            read().map_err(|e| sql_error(&e))
        })
        .await
    }

    /// The jobs sent to the actor that it hasn't taken yet: a test's barrier (QA-031), which
    /// sees a call wait in the queue of a parked actor ([`StateDb::park`]).
    pub fn queued(&self) -> usize {
        lock(&self.jobs)
            .as_ref()
            .map_or(0, |jobs| jobs.max_capacity() - jobs.capacity())
    }

    /// Parks the actor for a backup's pause (ARCH-084, OPS-074): once the jobs queued before
    /// it have run, the actor holds its connection and runs nothing else (reads and writes wait
    /// in its queue) until the returned [`Parked`] is dropped. [`StateDb::close`] waits for
    /// that too.
    ///
    /// # Errors
    /// [`StateError::ActorGone`] when the actor has stopped.
    pub async fn park(&self) -> Result<Parked, StateError> {
        let (parked, is_parked) = oneshot::channel();
        let (orders, inbox) = std::sync::mpsc::channel::<ParkOrder>();
        let job: Job = Box::new(move |conn| {
            let _ = parked.send(());
            // Until the `Parked` is dropped (or never was taken: the receiver is gone at once).
            while let Ok(ParkOrder::VacuumInto(path, reply)) = inbox.recv() {
                let _ = reply.send(vacuum_checked(conn, &path));
            }
        });
        let jobs = lock(&self.jobs).clone().ok_or(StateError::ActorGone)?;
        jobs.send(job).await.map_err(|_| StateError::ActorGone)?;
        drop(jobs);
        is_parked.await.map_err(|_| StateError::ActorGone)?;
        Ok(Parked { orders })
    }

    /// Makes the actor panic. Used only by the test-channel tool `test.state_panic` (QA-012).
    pub async fn panic_actor(&self) {
        let Some(jobs) = lock(&self.jobs).clone() else {
            return;
        };
        let _ = jobs
            .send(Box::new(|_| {
                panic!("the state actor was asked to panic (test.state_panic)")
            }))
            .await;
    }

    /// Runs `f` on the actor's connection (the `jobs` module keeps its rows through it).
    pub(crate) async fn call<T, F>(&self, f: F) -> Result<T, StateError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, StateError> + Send + 'static,
    {
        let (reply, answer) = oneshot::channel();
        let asked = std::time::Instant::now();
        let job: Job = Box::new(move |conn| {
            let waited = asked.elapsed();
            let _ = reply.send((waited, f(conn)));
        });
        // A clone, so the lock is not held across the wait for room; it is dropped as soon as
        // the job is in, so it never keeps a closed actor running.
        let jobs = lock(&self.jobs).clone().ok_or(StateError::ActorGone)?;
        jobs.send(job).await.map_err(|_| StateError::ActorGone)?;
        drop(jobs);
        let (waited, done) = answer.await.map_err(|_| StateError::ActorGone)?;
        let ms = timing::ms(waited);
        if ms > 0 {
            tracing::debug!(target: timing::TARGET, id = "state database", ms, "wait");
        }
        done
    }
}

impl Drop for StateDb {
    /// Stops the actor and waits for it to close the connection.
    fn drop(&mut self) {
        self.close();
    }
}

/// A parked database actor ([`StateDb::park`]): it runs only the orders given here; dropping
/// this lets it go on with its queue.
#[derive(Debug)]
pub struct Parked {
    orders: std::sync::mpsc::Sender<ParkOrder>,
}

enum ParkOrder {
    VacuumInto(PathBuf, oneshot::Sender<Result<(), StateError>>),
}

impl std::fmt::Debug for ParkOrder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ParkOrder")
    }
}

impl Parked {
    /// Copies the database, on the parked connection, to `path` (a file that must not exist
    /// yet) with `VACUUM INTO`, then runs `PRAGMA integrity_check` on the copy, opened read-only
    /// (OPS-071, OPS-074).
    ///
    /// # Errors
    /// [`StateError::Corrupt`] when the copy's check isn't `ok`; [`StateError::Io`] when the
    /// copy or the check fails; [`StateError::ActorGone`] when the actor has stopped.
    pub async fn vacuum_into(&self, path: &Path) -> Result<(), StateError> {
        let (reply, answer) = oneshot::channel();
        self.orders
            .send(ParkOrder::VacuumInto(path.to_path_buf(), reply))
            .map_err(|_| StateError::ActorGone)?;
        answer.await.map_err(|_| StateError::ActorGone)?
    }
}

/// [`Parked::vacuum_into`] on the actor's thread. Its errors carry SQLite's error code only,
/// never SQLite's message, which can name the file (a backup's errors hold no path).
fn vacuum_checked(conn: &Connection, path: &Path) -> Result<(), StateError> {
    let coded = |step: &str, e: &rusqlite::Error| {
        let code = e
            .sqlite_error_code()
            .map_or_else(|| "no SQLite code".to_string(), |c| format!("{c:?}"));
        match e.sqlite_error_code() {
            Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => {
                StateError::Corrupt(format!("{step} failed ({code})"))
            }
            _ => StateError::Io(format!("{step} failed ({code})")),
        }
    };
    let into = path
        .to_str()
        .ok_or_else(|| StateError::Io("the copy's path isn't Unicode".to_string()))?;
    conn.execute("VACUUM INTO ?1", [into])
        .map_err(|e| coded("VACUUM INTO", &e))?;
    let copy =
        sqlite_files::open_untouched(path, true).map_err(|e| coded("opening the copy", &e))?;
    let report = copy
        .prepare("PRAGMA integrity_check")
        .and_then(|mut q| {
            q.query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .map_err(|e| coded("the copy's integrity_check", &e));
    copy.close()
        .map_err(|(_, e)| coded("closing the copy", &e))?;
    let report = report?;
    if report != ["ok"] {
        // integrity_check names pages, tables and indexes, never the file.
        return Err(StateError::Corrupt(report.join("; ")));
    }
    Ok(())
}

/// Locks `m`; its value (an `Option` taken at most once) stays usable after a panic.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The actor: runs jobs in order until every sender is gone. A panicking job ends it:
/// `on_fatal("state")` once, then the inbox is dropped, so every queued and later call gets
/// [`StateError::ActorGone`] (a caller waiting for room too). The panic is reported to
/// `diagnostics` as `core.bug` first; ending without one is a good run of this database's actor.
fn run_actor(
    mut conn: Connection,
    inbox: &mut mpsc::Receiver<Job>,
    on_fatal: &OnFatal,
    diagnostics: &DiagnosticsSink,
) {
    let database = conn.path().unwrap_or_default().to_string();
    let op = Op::new("state.actor", &database);
    while let Some(job) = inbox.blocking_recv() {
        if let Err(panic) = panics::catch(|| job(&mut conn)) {
            let thread = std::thread::current().name().unwrap_or("?").to_string();
            tracing::error!(thread, "the state actor panicked; its database is closed");
            diagnostics.report(
                &codes::CORE_BUG,
                PlaceComponent::Process,
                CORE_PROCESS, op,
                "The core's database worker met a fault in its own code and stopped, so the core stops too.",
                panics::with(panic, serde_json::json!({"thread": thread})),
            );
            on_fatal("state");
            return;
        }
    }
    diagnostics.passed(&codes::CORE_BUG, PlaceComponent::Process, CORE_PROCESS, op);
}

/// Step 1 of the open order: an existing file with a hot rollback journal beside it is
/// refused before SQLite sees it, since any open would roll the journal back.
/// A journal that can't be read is refused too (fail closed).
fn refuse_hot_journal(path: &Path) -> Result<(), StateError> {
    match sqlite_files::has_hot_journal(path) {
        Ok(false) => Ok(()),
        Ok(true) => Err(StateError::HotJournal),
        Err(e) => Err(StateError::Io(format!(
            "the rollback journal beside {} can't be read: {e}",
            path.display()
        ))),
    }
}

/// Whether a database file may have a live writer while it is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Quiet {
    /// No other process may write it: `immutable=1` is safe.
    Yes,
    /// Another core may be writing it: never `immutable=1`.
    No,
}

/// Step 2 of the open order: an existing file, read-only (`sqlite_files::open_untouched`).
/// `quick_check` must say `ok`, and `user_version` must be between 0 and `known`; returns it.
fn check_existing(path: &Path, known: i64, quiet: Quiet) -> Result<i64, StateError> {
    let conn =
        sqlite_files::open_untouched(path, quiet == Quiet::Yes).map_err(|e| sql_error(&e))?;
    let checked = (|| -> rusqlite::Result<(Vec<String>, i64)> {
        let report = conn
            .prepare("PRAGMA quick_check")?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let found = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        Ok((report, found))
    })();
    conn.close().map_err(|(_, e)| sql_error(&e))?;
    let (report, found) = checked.map_err(|e| sql_error(&e))?;
    if report != ["ok"] {
        return Err(StateError::Corrupt(report.join("; ")));
    }
    if found > known {
        return Err(StateError::TooNew { found, known });
    }
    if found < 0 {
        return Err(StateError::Corrupt(format!(
            "user_version {found} is not a schema version"
        )));
    }
    Ok(found)
}

/// Seconds since the Unix epoch, UTC.
fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Before step 4 (OPS-082, OPS-083): copies the database `conn` has open (`path`) with
/// `VACUUM INTO` to `<root>\<utc>\<file>`, then prunes the copies older than 90 days. A second
/// copy within the same second takes the next free `-<n>` suffix (`suite-state-1.db`), never
/// the first one's place. A copy that fails is an error, and the caller migrates nothing; a
/// prune that fails is only logged.
fn copy_before_migration(
    conn: &Connection,
    path: &Path,
    copy: &PreMigration,
    now: i64,
    diagnostics: &DiagnosticsSink,
) -> Result<(), StateError> {
    let folder = copy.root.join(lil_schema::time::compact(now));
    let target = free_copy_name(&folder, &copy.file);
    let failed = |why: String| {
        StateError::Io(format!(
            "the copy of {} before its migration to {} failed ({why}); the migration didn't \
             start",
            path.display(),
            target.display()
        ))
    };
    let dir = target.parent().expect("a file in a folder");
    fsops::ensure_dir(dir).map_err(|e| failed(e.to_string()))?;
    let into = target
        .to_str()
        .ok_or_else(|| failed("the path isn't Unicode".to_string()))?;
    conn.execute("VACUUM INTO ?1", [into])
        .map_err(|e| failed(e.to_string()))?;
    tracing::info!(path = %path.display(), copy = %target.display(), "state.db copied before its migration");
    prune_pre_migration(&copy.root, now, diagnostics);
    Ok(())
}

/// `folder\file`, or, when that is taken, `folder\<stem>-<n>.<ext>` with the least free `n`.
fn free_copy_name(folder: &Path, file: &str) -> PathBuf {
    let first = folder.join(file);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = file.rsplit_once('.').unwrap_or((file, ""));
    (1_u32..)
        .map(|n| {
            folder.join(if ext.is_empty() {
                format!("{stem}-{n}")
            } else {
                format!("{stem}-{n}.{ext}")
            })
        })
        .find(|p| !p.exists())
        .expect("a free name")
}

/// Removes the `<utc>` folders of `root` older than 90 days (OPS-082). A name that isn't a
/// `lil_schema::time::compact` stamp is left alone; those stamps sort as their times do. A
/// failure is reported to `diagnostics`, and the next migration's prune tries again.
fn prune_pre_migration(root: &Path, now: i64, diagnostics: &DiagnosticsSink) {
    // Each database's copies are their own subject (QA-114). One clean prune removes every
    // old copy, so it settles that subject.
    let root_key = root.to_string_lossy();
    let cutoff = lil_schema::time::compact(now - PRE_MIGRATION_KEPT_SECS);
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) => {
            tracing::warn!(root = %root.display(), error = %e, "the old pre-migration copies can't be listed");
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                PlaceComponent::Process,
                CORE_PROCESS, Op::new("state.prune_pre_migration", &root_key),
                &format!("The copies of the core's database kept before its updates can't be listed, so the old ones aren't removed: {e}"),
                serde_json::Value::Null,
            );
            return;
        }
    };
    let mut failed = false;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !is_compact_stamp(name) || name >= cutoff.as_str() {
            continue;
        }
        let old = root.join(name);
        match fsops::remove_dir_all(&old) {
            Ok(()) => {
                tracing::info!(copy = %old.display(), "a pre-migration copy older than 90 days removed")
            }
            Err(e) => {
                tracing::warn!(copy = %old.display(), error = %e, "an old pre-migration copy can't be removed");
                failed = true;
                diagnostics.report(
                    &codes::CORE_UPKEEP_FAILED,
                    PlaceComponent::Process,
                    CORE_PROCESS, Op::new("state.prune_pre_migration", &root_key),
                    &format!("A copy of the core's database kept before an update, older than 90 days, can't be removed: {e}"),
                    serde_json::json!({"copy": name}),
                );
            }
        }
    }
    if !failed {
        diagnostics.settled(
            &codes::CORE_UPKEEP_FAILED,
            PlaceComponent::Process,
            CORE_PROCESS,
            Op::new("state.prune_pre_migration", &root_key),
        );
    }
}

/// `yyyymmddThhmmssZ`, as `lil_schema::time::compact` writes it.
fn is_compact_stamp(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() == 16
        && b[8] == b'T'
        && b[15] == b'Z'
        && b[..8].iter().chain(&b[9..15]).all(u8::is_ascii_digit)
}

/// Step 3: read-write (created if new), WAL, `synchronous=FULL`, `busy_timeout=5000`,
/// `foreign_keys=ON`.
fn open_read_write(path: &Path) -> Result<Connection, StateError> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| sql_error(&e))?;
    let configure = || -> rusqlite::Result<String> {
        conn.busy_timeout(BUSY_TIMEOUT)?;
        let mode: String =
            conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        Ok(mode)
    };
    let mode = configure().map_err(|e| sql_error(&e))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(StateError::Io(format!(
            "{} stays in journal mode {mode}, not wal",
            path.display()
        )));
    }
    Ok(conn)
}

enum Migrate {
    State(StateError),
    Sql(rusqlite::Error),
}

impl Migrate {
    fn into_state(self) -> StateError {
        match self {
            Migrate::State(e) => e,
            Migrate::Sql(e) => sql_error(&e),
        }
    }
}

impl From<rusqlite::Error> for Migrate {
    fn from(e: rusqlite::Error) -> Migrate {
        Migrate::Sql(e)
    }
}

/// Step 4: applies the missing migrations, each in its own `BEGIN IMMEDIATE` that re-reads
/// `user_version`. Returns the final `user_version`.
fn migrate(conn: &mut Connection, migrations: &[&str]) -> Result<i64, Migrate> {
    let known = i64::try_from(migrations.len()).expect("a handful of migrations");
    loop {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > known {
            return Err(Migrate::State(StateError::TooNew {
                found: version,
                known,
            }));
        }
        let Ok(next) = usize::try_from(version) else {
            return Err(Migrate::State(StateError::Corrupt(format!(
                "user_version {version} is not a schema version"
            ))));
        };
        let Some(migration) = migrations.get(next) else {
            // Up to date; the transaction wrote nothing and rolls back.
            return Ok(version);
        };
        tx.execute_batch(migration)?;
        tx.pragma_update(None, "user_version", version + 1)?;
        tx.commit()?;
        tracing::info!(version = version + 1, "state.db migrated");
    }
}

/// Deletes the `running` rows of calls that died with an earlier core and, in a workspace
/// database, the hold markers of its holds (APP-104: holds live in memory, so none outlives
/// its core).
fn release_running(conn: &mut Connection, scope: StateScope) -> rusqlite::Result<()> {
    let released = conn.execute("DELETE FROM idempotency WHERE state = 'running'", [])?;
    if released > 0 {
        tracing::info!(
            released,
            "running idempotency rows of an earlier core released"
        );
    }
    if scope == StateScope::Workspace {
        let cleared = conn.execute("DELETE FROM hold_markers", [])?;
        if cleared > 0 {
            tracing::info!(cleared, "hold markers of an earlier core cleared");
        }
    }
    Ok(())
}

fn idem_begin(
    conn: &mut Connection,
    scope_key: &str,
    key: &str,
    args_hash: &str,
    now_utc_secs: i64,
) -> rusqlite::Result<IdemBegin> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let pruned = tx.execute(
        PRUNE_DONE_SQL,
        params![now_utc_secs.saturating_sub(DONE_KEPT_SECS)],
    )?;
    if pruned > 0 {
        tracing::info!(pruned, "idempotency rows older than 30 days pruned");
    }
    // The confirmations' history goes with them; a pending one is kept (it expires first).
    let pruned = tx.execute(
        PRUNE_CONFIRMATIONS_SQL,
        params![now_utc_secs.saturating_sub(DONE_KEPT_SECS)],
    )?;
    if pruned > 0 {
        tracing::info!(pruned, "confirmations older than 30 days pruned");
    }
    // A finished key expires 7 days after it finished (CORE-016); one waiting on a
    // confirmation doesn't.
    let expired = tx.execute(
        "DELETE FROM idempotency
         WHERE scope = ?1 AND key = ?2 AND state = 'done'
           AND COALESCE(finished_utc, created_utc) <= ?3
           AND CASE WHEN json_valid(outcome) THEN json_extract(outcome, '$.status') END
               IS NOT 'pending_confirmation'",
        params![
            scope_key,
            key,
            now_utc_secs.saturating_sub(FINISHED_KEY_SECS)
        ],
    )?;
    if expired > 0 {
        tracing::info!(
            key,
            "an idempotency key finished 7 days ago or more expired"
        );
    }
    let row: Option<(String, String, Option<String>)> = tx
        .query_row(
            "SELECT args_hash, state, outcome FROM idempotency WHERE scope = ?1 AND key = ?2",
            params![scope_key, key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let begin = match row {
        None => {
            tx.execute(
                "INSERT INTO idempotency (scope, key, args_hash, state, created_utc)
                 VALUES (?1, ?2, ?3, 'running', ?4)",
                params![scope_key, key, args_hash, now_utc_secs],
            )?;
            IdemBegin::Fresh
        }
        Some((hash, _, _)) if hash != args_hash => IdemBegin::Conflict,
        Some((_, state, outcome)) if state == "done" => {
            IdemBegin::Replay(outcome.unwrap_or_default())
        }
        Some(_) => IdemBegin::InProgress,
    };
    tx.commit()?;
    Ok(begin)
}

/// The suite database, opened at start, and the workspace databases, opened on first use.
pub struct StateRegistry {
    env: Env,
    on_fatal: OnFatal,
    /// Where its databases report a background failure (the core's route).
    diagnostics: DiagnosticsSink,
    suite: Arc<StateDb>,
    /// The workspace databases and the closed flag, under one lock.
    workspaces: Arc<Mutex<Workspaces>>,
    /// Held shared by each blocking workspace open from its closed check until its database
    /// is open; [`StateRegistry::close`] takes it exclusively once it has set the flag, so no
    /// open is still migrating or releasing rows when `close` returns.
    opening: Arc<RwLock<()>>,
}

/// One cell per workspace id and access: the lock is held only to find a cell or to close.
#[derive(Default)]
struct Workspaces {
    cells: HashMap<(String, Access), Arc<OnceCell<Arc<StateDb>>>>,
    /// Set by [`StateRegistry::close`]: no database is opened any more.
    closed: bool,
}

impl std::fmt::Debug for StateRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StateRegistry")
            .field("suite", &self.suite)
            .finish_non_exhaustive()
    }
}

impl StateRegistry {
    /// Opens the suite `state.db` at `env.suite_state_db()` (CORE-005), copying it first when a
    /// migration is pending (OPS-082).
    ///
    /// # Errors
    /// As [`StateDb::open`].
    pub fn open(env: &Env, on_fatal: OnFatal) -> Result<StateRegistry, StateError> {
        StateRegistry::open_reporting(env, on_fatal, DiagnosticsSink::unrouted())
    }

    /// [`StateRegistry::open`], its databases reporting their background failures to
    /// `diagnostics` (the core's route; the server opens it so).
    ///
    /// # Errors
    /// As [`StateDb::open`].
    pub fn open_reporting(
        env: &Env,
        on_fatal: OnFatal,
        diagnostics: DiagnosticsSink,
    ) -> Result<StateRegistry, StateError> {
        let suite = StateDb::open_named(
            &env.suite_state_db(),
            StateScope::Suite,
            StateScope::Suite.thread_name().to_string(),
            Some(&PreMigration::suite(env)),
            on_fatal.clone(),
            &diagnostics,
        )?;
        Ok(StateRegistry {
            env: env.clone(),
            on_fatal,
            diagnostics,
            suite: Arc::new(suite),
            workspaces: Arc::new(Mutex::new(Workspaces::default())),
            opening: Arc::new(RwLock::new(())),
        })
    }

    /// Closes every database: the suite one and each workspace one opened so far, after the
    /// jobs already queued on them have run (a blocking call). Later calls on them return
    /// [`StateError::ActorGone`], and no workspace database is opened any more. The core
    /// calls it at the end of its shutdown, before it releases its pipe, so a new core that
    /// claims the pipe never finds this one still writing (ARCH-021).
    pub fn close(&self) {
        // The flag and the cells are read under one lock: see `for_workspace`.
        let cells: Vec<_> = {
            let mut workspaces = lock(&self.workspaces);
            workspaces.closed = true;
            workspaces.cells.values().cloned().collect()
        };
        // Waits for the opens that passed their check before the flag was set: they finish
        // (migrations, stale rows) now, not after this returns. Later ones see the flag.
        drop(self.opening.write().unwrap_or_else(PoisonError::into_inner));
        self.suite.close();
        for cell in cells {
            if let Some(db) = cell.get() {
                db.close();
            }
        }
    }

    /// The suite database.
    pub fn suite(&self) -> &StateDb {
        &self.suite
    }

    /// The suite database, shared: a job without a workspace holds it (`JobCtx::state`).
    pub fn suite_db(&self) -> Arc<StateDb> {
        self.suite.clone()
    }

    /// The database of `ws` at `Env::workspace_local_dir(ws)\state.db` (CORE-005), opened on
    /// first use and then cached per access: one actor per file and access (QA-012).
    ///
    /// [`Access::ReadWrite`] (the caller holds `core.lock`) checks, migrates and releases the
    /// stale `running` rows; [`Access::ReadOnly`] is [`StateDb::open_read_only`], which changes
    /// nothing and creates nothing (ARCH-028).
    ///
    /// The open (folder, `quick_check`, migrations) runs on a blocking thread behind the
    /// workspace's own once-cell, so concurrent callers for the same workspace wait for one
    /// open and other workspaces are not held up. A failed open is retried by the next call.
    ///
    /// # Errors
    /// As [`StateDb::open`]; [`StateError::Io`] if the workspace's local folder cannot be
    /// worked out or the blocking open did not finish; [`StateError::ActorGone`] once the
    /// registry is closed.
    pub async fn for_workspace(
        &self,
        ws: &WorkspaceRef,
        access: Access,
    ) -> Result<Arc<StateDb>, StateError> {
        let cell = {
            let mut workspaces = lock(&self.workspaces);
            if workspaces.closed {
                return Err(StateError::ActorGone);
            }
            workspaces
                .cells
                .entry((ws.id.clone(), access))
                .or_default()
                .clone()
        };
        let db = cell
            .get_or_try_init(|| {
                let (env, on_fatal, ws) = (self.env.clone(), self.on_fatal.clone(), ws.clone());
                let diagnostics = self.diagnostics.clone();
                let (workspaces, opening) = (self.workspaces.clone(), self.opening.clone());
                async move {
                    tokio::task::spawn_blocking(move || {
                        open_workspace_db(
                            &env,
                            on_fatal,
                            &diagnostics,
                            &ws,
                            access,
                            &workspaces,
                            &opening,
                        )
                    })
                    .await
                    .map_err(|e| {
                        StateError::Io(format!("opening the workspace database stopped: {e}"))
                    })?
                }
            })
            .await?;
        // A database opened while `close` ran. The cell was filled before this takes the lock,
        // and `close` sets the flag and copies the cells under the same lock: if `close` came
        // first this sees the flag and closes the database; otherwise `close` finds it in its
        // cell. Either way none stays open.
        let closed = lock(&self.workspaces).closed;
        if closed {
            db.close();
            return Err(StateError::ActorGone);
        }
        Ok(db.clone())
    }

    /// The read-write database of the workspace `id`, if it is open (a call in the workspace
    /// opened it): the confirmations of that scope live there.
    pub fn workspace_db(&self, id: &str) -> Option<Arc<StateDb>> {
        let workspaces = lock(&self.workspaces);
        if workspaces.closed {
            return None;
        }
        workspaces
            .cells
            .get(&(id.to_string(), Access::ReadWrite))
            .and_then(|cell| cell.get().cloned())
    }

    /// The writable databases open now: the suite one and each read-write workspace one,
    /// with the workspace id (`"none"` for the suite).
    pub fn writable_dbs(&self) -> Vec<(String, Arc<StateDb>)> {
        let mut dbs = vec![(lil_protocol::NO_WORKSPACE.to_string(), self.suite.clone())];
        let workspaces = lock(&self.workspaces);
        if workspaces.closed {
            return dbs;
        }
        for ((id, access), cell) in &workspaces.cells {
            if *access == Access::ReadWrite
                && let Some(db) = cell.get()
            {
                dbs.push((id.clone(), db.clone()));
            }
        }
        dbs
    }

    /// Closes the databases of the workspace `id` (each access), after their queued jobs, and
    /// forgets them, so a later [`StateRegistry::for_workspace`] opens the file again (a
    /// blocking call). The workspace hub calls it when it closes a workspace, before it lets
    /// go of `core.lock`.
    pub fn close_workspace(&self, id: &str) {
        let cells: Vec<_> = {
            let mut workspaces = lock(&self.workspaces);
            [Access::ReadWrite, Access::ReadOnly]
                .into_iter()
                .filter_map(|access| workspaces.cells.remove(&(id.to_string(), access)))
                .collect()
        };
        for cell in cells {
            if let Some(db) = cell.get() {
                db.close();
            }
        }
    }
}

/// The blocking part of [`StateRegistry::for_workspace`]: opens `ws`'s database. Its thread
/// may run only after [`StateRegistry::close`] has returned, so it checks the closed flag
/// first, under the workspaces lock as `close` sets it, and is then refused before it creates,
/// migrates or releases anything. It holds `opening` shared until the database is open.
fn open_workspace_db(
    env: &Env,
    on_fatal: OnFatal,
    diagnostics: &DiagnosticsSink,
    ws: &WorkspaceRef,
    access: Access,
    workspaces: &Mutex<Workspaces>,
    opening: &RwLock<()>,
) -> Result<Arc<StateDb>, StateError> {
    let _opening = opening.read().unwrap_or_else(PoisonError::into_inner);
    if lock(workspaces).closed {
        return Err(StateError::ActorGone);
    }
    let dir = env
        .workspace_local_dir_for(&ws.path, &ws.id)
        .map_err(|e| StateError::Io(e.to_string()))?;
    let path = dir.join("state.db");
    let thread = format!("lil-state-ws-{}", ws.id);
    match access {
        Access::ReadWrite => StateDb::open_named(
            &path,
            StateScope::Workspace,
            thread,
            Some(&PreMigration::workspace(env, &ws.id)),
            on_fatal,
            diagnostics,
        ),
        Access::ReadOnly => StateDb::open_read_only_named(
            &path,
            StateScope::Workspace,
            thread,
            on_fatal,
            diagnostics,
        ),
    }
    .map(Arc::new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lil_testkit::damaged_index::{db_check, leave_a_job_out_of_its_index};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    /// Two copies within one second (one `<utc>` folder) never overwrite each other: the second
    /// takes the next free `-<n>` suffix, and the stamp folder stays prunable.
    #[test] // spec: OPS-082, OPS-083
    fn copies_within_one_second_take_the_next_free_suffix() {
        let dir = tempfile::tempdir().unwrap();
        let copy = PreMigration {
            root: dir.path().join("pre-migration"),
            file: "suite-state.db".to_string(),
        };
        let now = 1_800_000_000;
        let conn = Connection::open_in_memory().unwrap();
        for n in 0..3 {
            conn.execute_batch(&format!("CREATE TABLE t{n} (x INTEGER);"))
                .unwrap();
            copy_before_migration(
                &conn,
                Path::new("state.db"),
                &copy,
                now,
                &DiagnosticsSink::unrouted(),
            )
            .unwrap();
        }
        let folder = copy.root.join(lil_schema::time::compact(now));
        let mut names: Vec<String> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            ["suite-state-1.db", "suite-state-2.db", "suite-state.db"]
        );
        // Each is its own copy: the first holds one table, the third three.
        let tables = |name: &str| -> i64 {
            Connection::open(folder.join(name))
                .unwrap()
                .query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(tables("suite-state.db"), 1);
        assert_eq!(tables("suite-state-1.db"), 2);
        assert_eq!(tables("suite-state-2.db"), 3);
    }

    #[test] // spec: QA-012
    fn actor_panic_reports_fatal_once() {
        let dir = tempfile::tempdir().unwrap();
        let reports = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = reports.clone();
        let on_fatal: OnFatal = Arc::new(move |what: &str| seen.lock().unwrap().push(what.into()));
        let db = StateDb::open(&dir.path().join("state.db"), StateScope::Suite, on_fatal).unwrap();
        let rt = runtime();

        // A call queued behind the panic, and calls made after it, all fail with ActorGone.
        let pending = rt.block_on(async {
            db.panic_actor().await;
            db.idem_begin("cli|none", "k", "h", 0).await
        });
        assert_eq!(pending, Err(StateError::ActorGone));
        rt.block_on(db.panic_actor());
        for _ in 0..3 {
            assert_eq!(
                rt.block_on(db.idem_finish("cli|none", "k", None)),
                Err(StateError::ActorGone)
            );
        }
        assert_eq!(rt.block_on(db.diagnostics()), Err(StateError::ActorGone));
        drop(db);
        assert_eq!(*reports.lock().unwrap(), ["state"]);
    }

    #[test] // spec: CORE-004
    fn fts5_and_json1_are_available() {
        let dir = tempfile::tempdir().unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        let on_fatal: OnFatal = Arc::new(move |_: &str| {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        let db = StateDb::open(&dir.path().join("state.db"), StateScope::Suite, on_fatal).unwrap();
        let json = runtime()
            .block_on(db.call(|conn| {
                let run = || -> rusqlite::Result<String> {
                    conn.execute_batch(
                        "CREATE VIRTUAL TABLE probe USING fts5(body);
                         INSERT INTO probe (body) VALUES ('Ünïcödé space');",
                    )?;
                    let hits: i64 = conn.query_row(
                        "SELECT count(*) FROM probe WHERE probe MATCH 'space'",
                        [],
                        |r| r.get(0),
                    )?;
                    assert_eq!(hits, 1);
                    conn.query_row("SELECT json('{}')", [], |r| r.get(0))
                };
                run().map_err(|e| sql_error(&e))
            }))
            .unwrap();
        assert_eq!(json, "{}");
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    /// `VACUUM INTO` copies an index as it is, without building it anew, so the copy of a
    /// database whose index misses a row misses it too. Such a database opens (the check at the
    /// start is the quick one), and its copy for a backup is refused.
    #[test] // spec: OPS-071, OPS-074
    fn a_copy_whose_index_misses_a_row_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (file, to) = (dir.path().join("state.db"), dir.path().join("copy.db"));
        let on_fatal: OnFatal = Arc::new(|_: &str| {});
        drop(StateDb::open(&file, StateScope::Workspace, on_fatal.clone()).unwrap());
        leave_a_job_out_of_its_index(&file);
        let missing = "row 1 missing from index jobs_idem";
        assert_eq!(db_check(&file, "quick_check"), "ok");
        assert_eq!(db_check(&file, "integrity_check"), missing);

        let db = StateDb::open(&file, StateScope::Workspace, on_fatal).unwrap();
        let copied = runtime().block_on(async { db.park().await.unwrap().vacuum_into(&to).await });
        assert_eq!(db_check(&to, "quick_check"), "ok");
        assert_eq!(db_check(&to, "integrity_check"), missing);
        assert_eq!(copied, Err(StateError::Corrupt(missing.to_string())));
    }

    /// A database whose actor is held inside a job until the returned sender is used, with
    /// [`STATE_QUEUE`] more jobs queued behind it (each counts itself in the returned counter).
    fn held_and_full(db: &StateDb) -> (std::sync::mpsc::Sender<()>, Arc<AtomicUsize>) {
        let jobs = lock(&db.jobs).clone().expect("the database is open");
        assert_eq!(jobs.max_capacity(), STATE_QUEUE);
        let (started_tx, started) = std::sync::mpsc::channel();
        let (release, held) = std::sync::mpsc::channel::<()>();
        jobs.try_send(Box::new(move |_| {
            started_tx.send(()).unwrap();
            let _ = held.recv();
        }))
        .unwrap_or_else(|_| panic!("the empty queue refused a job"));
        started.recv().expect("the actor took the holding job");
        let ran = Arc::new(AtomicUsize::new(0));
        for n in 0..STATE_QUEUE {
            let ran = ran.clone();
            jobs.try_send(Box::new(move |_| {
                ran.fetch_add(1, Ordering::SeqCst);
            }))
            .unwrap_or_else(|_| panic!("the queue was full after {n} jobs"));
        }
        let full = jobs.try_send(Box::new(|_| {}));
        assert!(
            matches!(full, Err(mpsc::error::TrySendError::Full(_))),
            "the queue takes more than {STATE_QUEUE} jobs"
        );
        (release, ran)
    }

    #[test] // spec: QA-012
    fn state_queue_is_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let on_fatal: OnFatal = Arc::new(|_: &str| {});
        let db = StateDb::open(&dir.path().join("state.db"), StateScope::Suite, on_fatal).unwrap();
        let (release, ran) = held_and_full(&db);

        // A caller with a full queue waits for room; it neither fails nor blocks its thread.
        runtime().block_on(async {
            let mut call = std::pin::pin!(db.diagnostics());
            tokio::select! {
                biased;
                answer = &mut call => panic!("answered with a full queue: {answer:?}"),
                () = std::future::ready(()) => {}
            }
            release.send(()).unwrap();
            let diagnostics = call.await.expect("answered once there was room");
            assert_eq!(diagnostics.journal_mode, "wal");
        });
        assert_eq!(ran.load(Ordering::SeqCst), STATE_QUEUE);
    }

    #[test] // spec: ARCH-021, CORE-016
    fn a_workspace_open_that_runs_after_close_changes_nothing() {
        let env = lil_testkit::TestEnv::new();
        let reg = StateRegistry::open(&env.env, Arc::new(|_: &str| {})).unwrap();
        let folder = std::fs::canonicalize(env.make_workspace("late")).unwrap();
        let text = folder.to_string_lossy().into_owned();
        let ws = WorkspaceRef {
            id: Env::workspace_id(&folder),
            path: PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)),
        };
        let db = env
            .env
            .workspace_local_dir_for(&ws.path, &ws.id)
            .unwrap()
            .join("state.db");
        reg.close();

        // The blocking open as it runs when its thread starts only after `close` returned:
        // refused before it creates, migrates or releases anything (no timing involved).
        let late = open_workspace_db(
            &reg.env,
            reg.on_fatal.clone(),
            &reg.diagnostics,
            &ws,
            Access::ReadWrite,
            &reg.workspaces,
            &reg.opening,
        );
        assert!(matches!(late, Err(StateError::ActorGone)), "{late:?}");
        assert!(!db.exists(), "{} was created after close", db.display());
    }

    #[test] // spec: CORE-004, QA-062
    fn suite_schema_constant_matches_the_migrations() {
        assert_eq!(
            i64::try_from(SUITE_MIGRATIONS.len()).unwrap(),
            lil_schema::SUITE_STATE_SCHEMA,
            "lil doctor tells a newer suite state.db apart by this constant"
        );
        assert_eq!(
            i64::try_from(WORKSPACE_MIGRATIONS.len()).unwrap(),
            lil_schema::WORKSPACE_STATE_SCHEMA,
            "lil doctor tells a newer workspace state.db apart by this constant"
        );
    }

    #[test] // spec: ARCH-021, QA-012
    fn close_drains_a_full_queue() {
        let dir = tempfile::tempdir().unwrap();
        let on_fatal: OnFatal = Arc::new(|_: &str| {});
        let db = Arc::new(
            StateDb::open(&dir.path().join("state.db"), StateScope::Suite, on_fatal).unwrap(),
        );
        let (release, ran) = held_and_full(&db);

        // `close` waits for the queued jobs; with the queue full it still ends.
        let closing = std::thread::spawn({
            let db = db.clone();
            move || db.close()
        });
        release.send(()).unwrap();
        closing.join().expect("close ended");
        assert_eq!(ran.load(Ordering::SeqCst), STATE_QUEUE);
        assert!(db.is_closed());
        assert_eq!(
            runtime().block_on(db.diagnostics()),
            Err(StateError::ActorGone)
        );
    }
}
