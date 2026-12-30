//! `diagnostics.db` (QA-105; PDF-R6; Appendix M "The store"): Diagnostics' own store in the
//! local folder (`Env::local_dir()`, §1.6), SQLite in WAL mode, `user_version` [`USER_VERSION`].
//!
//! - **Tables:** `findings`, `finding_keys`, `occurrences`, `errors` (the error outcomes
//!   `diagnostics.recent` reports), `events` (the event log's events), `env_records`, `runs`,
//!   `fix_runs`, `heartbeats` and `meta`. A finding's `state` and `verified_fixed_at` are what
//!   pinning reads; its state machine is in [`super::findings`]. A finding's `ops` keeps the ids
//!   of the operations that ever met it (fixed ids, never their subjects), across its episodes.
//!   An occurrence row counts the repeats of its time
//!   ([`Row::Repeats`] raises its count).
//! - **`env_records`** holds each distinct environment record once, by its hash
//!   ([`Row::EnvRecord`]; writing it again only moves its `at` on); **`runs`** a row per core
//!   start and per job run ([`Row::Run`], written whole when the run's record is taken and
//!   again when it ends; [`super::envrecord`]); [`Row::EnvFill`] gives the occurrences written
//!   in a run before its record was taken that record. An occurrence row also keeps the id of
//!   the run it happened in (`run`, internal), which "what changed" starts from.
//! - **`meta`** keeps `env_key`, this install's random key for the environment records'
//!   HMACs ([`Store::env_key`]): made the first time a record is taken, never bundled and
//!   never shown; and `replaced_at`, when this file was made though the suite had been used
//!   before ([`Store::replaced_at`]): the earlier file was damaged and set aside, or is gone,
//!   and what it knew with it. A value that isn't a time becomes the time of the open that
//!   finds it, and so does one later than now, once [`clock_settled`] says that the clock is
//!   right: a clock that stood ahead wrote it, and every orphan would look older for good.
//! - **`finding_keys`** holds, for each finding, the keys of the operations that met it in its
//!   current episode (at most [`super::findings::MAX_KEYS`]; a key is a 64-bit hash of the
//!   operation's whole subject, a path or an id, with its operation's id), and while it carries
//!   a claim each key's good runs (`runs`, QA-114). It is internal: never shown, never put in a
//!   bundle. A key row is written once (`INSERT OR IGNORE`); a finding's rows go when it is
//!   verified fixed or dismissed.
//! - **One writer.** A thread of its own owns every write. [`Store::write`] only queues rows on
//!   an unbounded channel, and the bus's [`EventSink`] only pushes each event's line onto a
//!   buffer (waking the writer at a batch's first event and at its [`BATCH_ROWS`]th), so
//!   neither a tool call nor `EventBus::publish` ever waits on the disk; the writer takes its
//!   rows in batches ([`BATCH_ROWS`] or [`BATCH_EVERY`], whichever comes first), one
//!   transaction each. The buffer holds at most [`MAX_QUEUED_EVENTS`]; an event past it, or
//!   after the writer has stopped (closed, or panicked), is not taken, and the bus counts it as
//!   dropped (`store_queue_full`). Every event the sink takes before the store closes is
//!   committed: the writer stops taking events, under the buffer's lock, before its last
//!   commit. Reads ([`Store::flush`] first, when they must see every queued row) go through
//!   a read-only connection of their own, so in WAL a read neither waits behind a commit nor
//!   holds one up; a store in memory has only the writer's, which its reads share.
//! - **The event log** (APP-134, QA-106; Appendix M "The event log"): the sink keeps every
//!   event but APP-134's leave-outs (the bus says which), each as its `lil/event` line as
//!   published, with its data's `kind`; a leave-out isn't kept and isn't a drop. The writer
//!   hands each batch's lines to the event scrub ([`Store::set_event_scrub`]: its data
//!   redacted, the paths in its free text and path values cut) before it commits them; the
//!   server sets it before the bus has the sink. [`Store::events`] reads them back by the row
//!   id, which goes up in the order the bus published them and is never given twice
//!   (`AUTOINCREMENT`: a prune that empties the table doesn't start it again); `events_topic`
//!   (topic, id) serves its `topics` filter, one ordered read per topic.
//! - **Migration:** forward only. Before a migration from an older version the writer copies
//!   the file to `diagnostics.db.v<old version>` with `VACUUM INTO` (an existing copy of that
//!   version is kept; the copy gets that name once it is whole, so an interrupted one is made
//!   again); a new, empty file is no migration. A migrated file is then vacuumed
//!   into `auto_vacuum = INCREMENTAL`, as a new file is made. A file of a newer version is
//!   left alone, as a store that can't open (below).
//! - **Pruning** ([`Store::prune`]) runs when the writer starts and every [`PRUNE_EVERY`] of the
//!   clock's monotonic time:
//!   first the rows of `occurrences`, `errors`, `events` and `runs` older than [`KEEP_FOR`],
//!   and the environment records stored that long ago that no occurrence or run names any more,
//!   and each closed finding, with its keys and fix runs (but [`undone_put_backs`]), once its close
//!   and its last occurrence are both that old and none of its occurrences is left (the same
//!   problem met again is a new finding; [`Store::take_forgotten`] tells Diagnostics); then the
//!   oldest of `occurrences`, `errors` and `events` until the file's pages are under [`STORE_CAP`].
//!   A pinned row is never pruned by these: an occurrence of an open finding (any state but
//!   `verified_fixed` and `dismissed`) or of one verified fixed less than [`PINNED_AFTER_FIX`] ago;
//!   nor is a run a kept occurrence happened in, or the run such a finding's "what changed"
//!   compares against, and so neither is their record. When pinned evidence passes [`PINNED_CAP`],
//!   the largest finding's middle occurrences go first (it keeps its first [`KEEP_FIRST`] and last
//!   [`KEEP_LAST`]), then the next largest's, until it is under the cap or every finding is down to
//!   its ends. Each finding's middle goes oldest first, only as much of it as brings the evidence
//!   under the cap. The events within [`INCIDENT_MARGIN`] of a pinned occurrence are evidence too,
//!   and so are the log lines ([`super::kept_logs`]): kept as long as it is, in what the
//!   occurrences leave of [`PINNED_CAP`], the events first, the newest of each first. The freed
//!   pages are given back to the file system (`auto_vacuum = INCREMENTAL`).
//! - **A wrong wall clock** costs no history when it is more than [`CLOCK_KNOWN`] off and is
//!   set right within a day. Pruning by age waits until the store holds a row
//!   between [`CLOCK_SETTLED`] and [`CLOCK_KNOWN`] old, so for a day after the clock jumped far
//!   (or nothing was kept for that long). A clock less far ahead can't be told from a PC that
//!   was off that long, so it prunes by that much too early, and one that stays wrong is
//!   trusted once the store has kept rows under it for a day. A row goes by age only when every row
//!   written before it is that old too, and by size in the order the rows were written, so a row
//!   stamped while the clock stood behind is never the oldest.
//! - **A store that can't open or write** (Appendix M): [`Store::open`] never fails. A file
//!   that can't be opened, is read-only, is of a newer version or fails its migration gives a
//!   store with the same tables in memory (SQLite `:memory:`) for the run; a write that fails
//!   later moves the store to memory too, with a copy of what the file holds (each table that
//!   can still be read; the others empty) and that batch. [`Store::failed_writes`]
//!   counts a failed open, each write that failed on the file, and each batch kept in memory
//!   after that, and the first failure of the run is handed once to the hook
//!   Diagnostics sets ([`Store::set_unavailable_hook`]), which raises
//!   `diagnostics.store_unavailable`.
//! - **A damaged file** (one that isn't a database, or is malformed: at its open, in the rows a
//!   start loads, or at a later write; or one with a fix run that holds a value it can't have,
//!   as which put-backs you undid is then not known) is also set aside, as `diagnostics.db.damaged-<utc>`
//!   beside it with its side files (`fsops::set_aside_db`), so the next start makes a new one;
//!   the reason handed to the hook names it. This run stays in memory. Nothing is deleted, and
//!   any other file that can't be used stays where it is.
//!
//! Every other module reports through `Diagnostics`; none names the store.

use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lil_platform::Clock;
use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension, params};

use super::log_files::INCIDENT_MARGIN;
use crate::events::EventSink;
use crate::store::{PutBack, fsops, path_key};

/// The store's file name in the local folder.
pub const STORE_FILE: &str = "diagnostics.db";
/// `PRAGMA user_version` of `diagnostics.db`.
pub const USER_VERSION: i64 = 1;
/// The writer takes a batch once it holds this many rows (Appendix M "Values")…
pub const BATCH_ROWS: usize = 500;
/// …or this long after the batch's first row (Appendix M "Values").
pub const BATCH_EVERY: Duration = Duration::from_millis(250);
/// How long occurrences, error outcomes and events are kept (Appendix M "Values").
pub const KEEP_FOR: Duration = Duration::from_secs(90 * 24 * 3600);
/// The cap on the file's pages, the oldest rows going first (Appendix M "Values").
pub const STORE_CAP: u64 = 100_000_000;
/// The cap on pinned evidence, which [`KEEP_FOR`] and [`STORE_CAP`] don't prune (Appendix M
/// "Values").
pub const PINNED_CAP: u64 = 50_000_000;
/// How long a finding's evidence stays pinned after it is verified fixed (Appendix M "Values").
pub const PINNED_AFTER_FIX: Duration = Duration::from_secs(14 * 24 * 3600);
/// The occurrences of a finding that pinned evidence over [`PINNED_CAP`] always keeps: its
/// first ones…
pub const KEEP_FIRST: u32 = 20;
/// …and its last ones.
pub const KEEP_LAST: u32 = 20;
/// Pruning by age trusts the wall clock once a row it kept is this old by it…
const CLOCK_SETTLED: Duration = Duration::from_secs(24 * 3600);
/// …and at most this old (module docs, "A wrong wall clock").
const CLOCK_KNOWN: Duration = Duration::from_secs(30 * 24 * 3600);
/// How often the writer prunes, after the prune at its start.
pub const PRUNE_EVERY: Duration = Duration::from_secs(3600);

/// The most events the bus's sink queues for the writer: 200 batches, far above what a burst
/// leaves queued while the writer keeps up (at about 700 bytes a line, 70 MB at most).
pub const MAX_QUEUED_EVENTS: usize = 100_000;
/// How long a reader or the writer waits for the file's lock.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// The tables of version 1 (PDF-R6).
const SCHEMA_V1: &str = "
CREATE TABLE findings (
    key TEXT PRIMARY KEY NOT NULL,
    id TEXT NOT NULL,
    code TEXT NOT NULL,
    place TEXT NOT NULL,
    state TEXT NOT NULL,
    first_at INTEGER NOT NULL,
    last_at INTEGER NOT NULL,
    occurrences INTEGER NOT NULL,
    verified_fixed_at INTEGER,
    snoozed_until INTEGER,
    claim TEXT,
    came_back_after TEXT,
    ops TEXT,
    dismissed_at INTEGER,
    notified INTEGER NOT NULL
);
CREATE INDEX findings_id ON findings (id);
CREATE TABLE finding_keys (
    finding TEXT NOT NULL,
    op_key TEXT NOT NULL,
    last_at INTEGER NOT NULL,
    runs INTEGER,
    PRIMARY KEY (finding, op_key)
);
CREATE TABLE occurrences (
    id INTEGER PRIMARY KEY,
    finding TEXT NOT NULL,
    at INTEGER NOT NULL,
    seq INTEGER NOT NULL,
    message TEXT NOT NULL,
    data TEXT,
    env_record TEXT,
    span TEXT,
    repeats INTEGER NOT NULL,
    run INTEGER
);
CREATE INDEX occurrences_finding ON occurrences (finding, at, seq);
CREATE INDEX occurrences_at ON occurrences (at);
CREATE TABLE errors (
    id INTEGER PRIMARY KEY,
    at INTEGER NOT NULL,
    code TEXT NOT NULL,
    tool TEXT,
    job_id TEXT,
    message TEXT NOT NULL
);
CREATE INDEX errors_at ON errors (at);
CREATE TABLE events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    at INTEGER NOT NULL,
    topic TEXT NOT NULL,
    seq INTEGER NOT NULL,
    kind TEXT,
    data TEXT NOT NULL
);
CREATE INDEX events_at ON events (at);
CREATE INDEX events_topic ON events (topic, id);
CREATE TABLE env_records (
    hash TEXT PRIMARY KEY,
    at INTEGER NOT NULL,
    record TEXT NOT NULL
);
CREATE TABLE runs (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    key TEXT,
    started INTEGER NOT NULL,
    ended INTEGER,
    env_hash TEXT,
    ok INTEGER,
    findings TEXT
);
CREATE INDEX runs_kind ON runs (kind, started);
CREATE TABLE fix_runs (
    id TEXT PRIMARY KEY,
    finding TEXT NOT NULL,
    fix TEXT NOT NULL,
    at INTEGER NOT NULL,
    result TEXT NOT NULL,
    undo TEXT
);
CREATE TABLE heartbeats (
    id TEXT PRIMARY KEY,
    last_run INTEGER NOT NULL,
    interval_s INTEGER NOT NULL
);
CREATE TABLE meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
";

/// The columns [`open_file`] checks beyond each table being there: those version 1 gained
/// before it was released (`diagnostics.db` reached no release before them), so a file an
/// earlier build made is put aside for the run rather than used.
const CHECKED_COLUMNS: [(&str, &str); 3] = [
    ("finding_keys", "finding, op_key, last_at, runs"),
    ("occurrences", "run"),
    ("findings", "ops, dismissed_at, notified"),
];

/// Entry `v` takes the file from version `v` to `v + 1`.
const MIGRATIONS: [&str; 1] = [SCHEMA_V1];

/// Every table of the current version.
pub const TABLES: [&str; 10] = [
    "findings",
    "finding_keys",
    "occurrences",
    "errors",
    "events",
    "env_records",
    "runs",
    "fix_runs",
    "heartbeats",
    "meta",
];

/// The findings whose occurrences are pinned (module docs), with parameter `?{n}` the time
/// (ms) at or before which a verification no longer pins.
fn pinned(n: u8) -> String {
    format!(
        "SELECT key FROM findings WHERE state NOT IN ('verified_fixed', 'dismissed') \
         OR (state = 'verified_fixed' AND verified_fixed_at > ?{n})"
    )
}

/// The id of the run "what changed" compares the finding of key `key` and id `id` (SQL
/// expressions) against ([`super::envrecord`]): of the runs of its first occurrence's run's kind
/// that started before that run, the newest that ended, with a record, without the finding;
/// NULL for none. The read and the prune share it, so the prune keeps what the read needs. Its
/// own tables' names (`base_run`, `first_run`, `o`) are not to be used by `key` and `id`.
fn base_run(key: &str, id: &str) -> String {
    format!(
        "(SELECT base_run.id FROM runs base_run JOIN runs first_run ON first_run.id = \
         (SELECT o.run FROM occurrences o WHERE o.finding = {key} ORDER BY o.at, o.seq, o.id \
         LIMIT 1) \
         WHERE base_run.kind = first_run.kind AND base_run.started < first_run.started \
         AND base_run.ended IS NOT NULL AND base_run.env_hash IS NOT NULL \
         AND instr(base_run.findings, '\"' || {id} || '\"') = 0 \
         ORDER BY base_run.started DESC, base_run.id DESC LIMIT 1)"
    )
}

/// An occurrence row's size as pinned evidence counts it against [`PINNED_CAP`]: its text
/// columns' bytes and 32 for the rest of the row.
const OCCURRENCE_BYTES: &str = "(length(CAST(message AS BLOB)) \
     + COALESCE(length(CAST(data AS BLOB)), 0) + COALESCE(length(env_record), 0) \
     + COALESCE(length(span), 0) + 32)";

/// An event row's size as pinned evidence.
const EVENT_BYTES: &str = "(length(CAST(data AS BLOB)) + 32)";

/// The condition on an `events` row in none of the windows [`keep_incidents`] left.
const LOOSE_EVENT: &str = "COALESCE((SELECT to_at FROM temp.incident WHERE from_at <= at \
     ORDER BY from_at DESC LIMIT 1), at - 1) < at";

/// One error outcome (`diagnostics.recent`'s rows). Times are ms since the Unix epoch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorRow {
    pub at_ms: i64,
    pub code: String,
    pub tool: Option<String>,
    pub job_id: Option<String>,
    pub message: String,
}

/// One published event (the event log).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRow {
    pub at_ms: i64,
    pub topic: String,
    pub seq: u64,
    /// Its data's string `kind`, if it has one.
    pub kind: Option<String>,
    /// Its `lil/event` line, as the bus published it (the `data` column).
    pub data: String,
}

/// One event the store kept, as [`Store::events`] reads it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredEvent {
    /// Its row id: higher for an event published later.
    pub id: i64,
    pub at_ms: i64,
    pub topic: String,
    pub seq: u64,
    /// Its `lil/event` line, as the bus published it.
    pub line: String,
}

/// A finding, written whole (an existing `key` is replaced). Its state machine is plan DF
/// Task 9's; pinning reads `state` and `verified_fixed_at_ms`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindingRow {
    /// The whole SHA-256 of its code, a line feed and its place.
    pub key: String,
    /// `F-` and the first 6 hex digits of `key`.
    pub id: String,
    pub code: String,
    pub place: String,
    /// `new`, `ongoing`, `came_back`, `snoozed`, `verifying`, `verified_fixed` or `dismissed`.
    pub state: String,
    pub first_at_ms: i64,
    pub last_at_ms: i64,
    pub occurrences: u64,
    /// When it became `verified_fixed`.
    pub verified_fixed_at_ms: Option<i64>,
    /// Until when it is `snoozed`.
    pub snoozed_until_ms: Option<i64>,
    /// Who claimed its fix (`{by, fix?, build?, at}`), as JSON.
    pub claim: Option<String>,
    /// The fix or build it came back after (`{fix?, build?}`), as JSON.
    pub came_back_after: Option<String>,
    /// The ids of the operations that ever met it, never their subjects, as a JSON array
    /// (module docs); `None` for none.
    pub ops: Option<String>,
    /// When it was last `dismissed`: its age once it is closed.
    pub dismissed_at_ms: Option<i64>,
    /// Whether the notification for its newest change of state is settled: posted, or kept back
    /// for good by the notifier's rules. One a cause or the rate cap holds back isn't.
    pub notified: bool,
}

/// One occurrence row of a finding (Appendix M "An occurrence").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OccurrenceRow {
    /// Its finding's `key`.
    pub finding: String,
    pub at_ms: i64,
    pub seq: u64,
    pub message: String,
    pub data: Option<String>,
    pub env_record: Option<String>,
    pub span: Option<String>,
    pub repeats: u64,
    /// The id of the `runs` row of the run it happened in: the run open in the nearest of its
    /// span and that span's ancestors, else this core's start ([`super::envrecord`]); `None`
    /// before the core start opens. Internal: "what changed" reads it, and no answer shows it.
    pub run: Option<i64>,
}

/// An operation key of a finding (the `finding_keys` table, module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyRow {
    /// Its finding's `key`.
    pub finding: String,
    /// The operation's key (`events::Op::key`).
    pub op_key: String,
    /// When the key was met first in the finding's current episode, in ms since the Unix epoch.
    pub last_at_ms: i64,
    /// While the finding carries a claim, the key's good runs since the claim; written by
    /// [`Row::KeyRuns`], so `None` on a key row written by [`Row::Key`].
    pub runs: Option<u64>,
}

/// A claim's good runs: `op_key`'s of the finding `finding` (every key of it, for `None`)
/// are now `runs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyRunsRow {
    pub finding: String,
    pub op_key: Option<String>,
    pub runs: u64,
}

/// A repeat within an occurrence row's time: the row of `finding` at `at_ms` and `seq` now
/// counts `repeats`, and holds `data` when the repeat changed it (its `limited`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepeatsRow {
    pub finding: String,
    pub at_ms: i64,
    pub seq: u64,
    pub repeats: u64,
    pub data: Option<String>,
}

/// A detector's or check's last run (the `heartbeats` table), written whole: a diagnostics
/// check's is written at each run, so the next core knows when each last ran (QA-108).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeartbeatRow {
    /// The detector's or check's id.
    pub id: String,
    /// When it last ran, in ms since the Unix epoch.
    pub last_run_ms: i64,
    pub interval_s: u64,
}

/// A fix run (the `fix_runs` table, QA-112), written whole: an undo replaces its row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixRunRow {
    /// `fr_<16 hex>`.
    pub id: String,
    /// Its finding's `key`.
    pub finding: String,
    /// The fix's id.
    pub fix: String,
    /// When it ran, in ms since the Unix epoch.
    pub at_ms: i64,
    /// `done`, `failed` or `undone`.
    pub result: String,
    /// What its undo needs, as JSON.
    pub undo: Option<String>,
}

/// An environment record (the `env_records` table), stored once per distinct hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvRecordRow {
    /// The SHA-256 of `record`, as lowercase hex.
    pub hash: String,
    /// When it was first stored, in ms since the Unix epoch.
    pub at_ms: i64,
    /// The record, as JSON.
    pub record: String,
}

/// A run (the `runs` table): a core start or a job's run, written whole (its `id` replaces
/// the earlier row of the same run).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRow {
    /// Made from its kind, key and start, so the run's later row replaces its first.
    pub id: i64,
    /// `core_start` or `job:<kind>`.
    pub kind: String,
    /// The core start's span id, or the job's id.
    pub key: String,
    pub started_ms: i64,
    /// `None` while it runs.
    pub ended_ms: Option<i64>,
    /// The hash of the environment record it ran under.
    pub env_hash: Option<String>,
    /// `None` while it runs.
    pub ok: Option<bool>,
    /// The ids of the findings that occurred in it, as a JSON list; `None` while it runs.
    pub findings: Option<String>,
}

/// What "what changed" compares for a finding ([`Store::changed_runs`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChangedRuns {
    /// The hash of the record its first occurrence kept happened under.
    pub record: Option<String>,
    /// Its first occurrence's run, when it had one and its row is kept.
    pub first: Option<RunRow>,
    /// The run it compares against ([`base_run`]).
    pub base: Option<RunRow>,
}

/// The columns of a `runs` row, as [`run_row`] reads them.
const RUN_COLUMNS: &str = "id, kind, key, started, ended, env_hash, ok, findings";

/// A `runs` row read with [`RUN_COLUMNS`].
fn run_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<RunRow> {
    Ok(RunRow {
        id: r.get(0)?,
        kind: r.get(1)?,
        key: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
        started_ms: r.get(3)?,
        ended_ms: r.get(4)?,
        env_hash: r.get(5)?,
        ok: r.get::<_, Option<i64>>(6)?.map(|v| v != 0),
        findings: r.get(7)?,
    })
}

/// The occurrences written in a run before its record was taken get it: each of `spans`'
/// occurrence rows since `since_ms` with no record ([`super::envrecord`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvFillRow {
    pub hash: String,
    pub spans: Vec<String>,
    pub since_ms: i64,
}

/// A row for [`Store::write`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Error(ErrorRow),
    Event(EventRow),
    Finding(FindingRow),
    /// A key of a finding, written once (`INSERT OR IGNORE`).
    Key(KeyRow),
    KeyRuns(KeyRunsRow),
    /// The keys of the finding of this `key` go.
    KeysCleared(String),
    Occurrence(OccurrenceRow),
    Repeats(RepeatsRow),
    Heartbeat(HeartbeatRow),
    FixRun(FixRunRow),
    /// Written once per hash (`INSERT OR IGNORE`).
    EnvRecord(EnvRecordRow),
    Run(RunRow),
    EnvFill(EnvFillRow),
}

/// What the writer is asked to do, in order.
enum Command {
    Rows(Vec<Row>),
    /// The bus's sink has events waiting ([`Shared::lines`]): the first of a batch, or
    /// [`BATCH_ROWS`] of them.
    Lines,
    /// Commit what is queued, then answer.
    Flush(Sender<()>),
    /// Commit what is queued, prune as of `now_ms`, then answer.
    Prune(i64, Sender<()>),
    /// Commit what is queued, close the file and stop.
    Close,
}

/// An event the bus published, as the sink queues it: its `lil/event` line, kept as it is.
struct Line {
    at_ms: i64,
    topic: Arc<str>,
    seq: u64,
    kind: Option<String>,
    line: Arc<str>,
}

/// The store's state shared by the writer and every handle.
struct Shared {
    /// The writer's connection; `None` once closed.
    conn: Mutex<Option<Connection>>,
    /// A read-only connection to the file for the reads, so a read never waits behind a commit
    /// nor holds one up (WAL); `None` in memory, and once closed ([`Shared::reads`]).
    reader: Mutex<Option<Connection>>,
    /// The events the bus's sink queued for the writer. A buffer rather than a message each:
    /// `publish` pays one uncontended lock and a push, and the writer is woken twice a batch.
    lines: Mutex<Vec<Line>>,
    /// The file, while the store is on it: a switch to memory copies it from here.
    file: Option<PathBuf>,
    /// The writer has stopped (closed, or panicked): the sink takes nothing more.
    writer_gone: AtomicBool,
    memory_only: AtomicBool,
    failed_writes: AtomicU64,
    /// The bytes of the events, and of the log lines, kept as pinned evidence (module docs).
    incident_events: AtomicU64,
    incident_logs: AtomicU64,
    /// Why the store went to memory, until the hook has been handed it.
    unavailable: Mutex<Unavailable>,
    /// What the writer makes of the events' lines before it keeps them; as published without.
    scrub: Mutex<Option<EventScrub>>,
    /// The keys of the closed findings the pruning removed ([`Store::take_forgotten`]).
    forgotten: Mutex<Vec<String>>,
}

#[derive(Default)]
struct Unavailable {
    why: Option<String>,
    hook: Option<UnavailableHook>,
    raised: bool,
}

impl Shared {
    fn conn(&self) -> MutexGuard<'_, Option<Connection>> {
        // A statement that failed leaves the connection usable.
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The connection the reads take: the reader on the file, else (in memory, or when the
    /// reader couldn't be opened) the writer's.
    fn reads(&self) -> MutexGuard<'_, Option<Connection>> {
        if !self.memory_only.load(Ordering::SeqCst) {
            let reader = self.reader.lock().unwrap_or_else(PoisonError::into_inner);
            if reader.is_some() {
                return reader;
            }
        }
        self.conn()
    }

    /// Closes the reader (the store went to memory, or closes).
    fn close_reader(&self) {
        let reader = self
            .reader
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(reader) = reader {
            let _ = reader.close();
        }
    }

    fn lines(&self) -> MutexGuard<'_, Vec<Line>> {
        self.lines.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn unavailable(&self) -> MutexGuard<'_, Unavailable> {
        self.unavailable
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Records that the store is in memory because of `why`; the first such reason of the run
    /// goes to the hook, once. Called with no connection lock held.
    fn went_to_memory(&self, why: String) {
        self.memory_only.store(true, Ordering::SeqCst);
        self.close_reader();
        let raise = {
            let mut u = self.unavailable();
            u.why.get_or_insert(why);
            u.take_raise()
        };
        if let Some((hook, why)) = raise {
            hook(&why);
        }
    }
}

/// The hook that raises `diagnostics.store_unavailable`.
pub type UnavailableHook = Box<dyn Fn(&str) + Send + Sync>;

/// What the writer makes of a batch of events' lines before it keeps them: one line for each,
/// in order ([`Store::set_event_scrub`]).
pub type EventScrub = Box<dyn Fn(&[Arc<str>]) -> Vec<String> + Send + Sync>;

impl Unavailable {
    /// The hook and the reason to hand it, once both are there; never twice.
    fn take_raise(&mut self) -> Option<(UnavailableHook, String)> {
        if self.raised || self.why.is_none() || self.hook.is_none() {
            return None;
        }
        self.raised = true;
        Some((self.hook.take()?, self.why.clone()?))
    }
}

/// `diagnostics.db` (module docs).
pub struct Store {
    shared: Arc<Shared>,
    tx: Sender<Command>,
    clock: Arc<dyn Clock>,
    writer: Mutex<Option<JoinHandle<()>>>,
    path: PathBuf,
    /// The row id of the first event this run keeps ([`Store::run_from`]).
    run_from: i64,
    /// This install's key for the environment records' HMACs, once asked for
    /// ([`Store::env_key`]).
    env_key: std::sync::OnceLock<[u8; 32]>,
    /// [`Store::replaced_at`].
    replaced_at: Option<i64>,
    /// The fix runs the file held at the open, until [`Store::take_fix_runs`].
    fix_runs: Mutex<Vec<FixRunRow>>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store")
            .field("path", &self.path)
            .field("memory_only", &self.is_memory_only())
            .finish_non_exhaustive()
    }
}

/// `t` as ms since the Unix epoch.
pub fn ms(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn ms_of(d: Duration) -> i64 {
    i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
}

/// The newest events below a row id (`?1`), newest first: on the rowid, no sort.
const EVENTS_NEWEST: &str =
    "SELECT id, at, topic, seq, data FROM events WHERE id < ?1 ORDER BY id DESC";
/// The same of one topic (`?1`) below a row id (`?2`): on `events_topic`, no sort.
const EVENTS_NEWEST_OF_TOPIC: &str =
    "SELECT id, at, topic, seq, data FROM events WHERE topic = ?1 AND id < ?2 ORDER BY id DESC";

/// The next row of `rows`, as a [`StoredEvent`].
fn next_stored(rows: &mut rusqlite::Rows<'_>) -> rusqlite::Result<Option<StoredEvent>> {
    let Some(r) = rows.next()? else {
        return Ok(None);
    };
    Ok(Some(StoredEvent {
        id: r.get(0)?,
        at_ms: r.get(1)?,
        topic: r.get(2)?,
        seq: u64::try_from(r.get::<_, i64>(3)?).unwrap_or(0),
        line: r.get(4)?,
    }))
}

/// A read-only connection to the store's file (the writer made it, in WAL), or `None`.
fn open_reader(path: &Path) -> Option<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    conn.busy_timeout(BUSY_TIMEOUT).ok()?;
    Some(conn)
}

impl Store {
    /// Opens (creating, or migrating forward) the store at `path` and starts its writer, which
    /// prunes first as of `clock`'s wall time. Never fails: a file that can't be had gives a
    /// store in memory for the run (module docs), [`Store::is_memory_only`].
    pub fn open(path: &Path, clock: Arc<dyn Clock>) -> Store {
        Store::open_after(path, clock, false)
    }

    /// [`Store::open`]; `used_before`: the suite ran on this PC before this start, so a file made
    /// now replaces an earlier one (module docs, `replaced_at`).
    pub fn open_after(path: &Path, clock: Arc<dyn Clock>, used_before: bool) -> Store {
        let opened = open_file(path, ms(clock.utc_now()), used_before);
        let (opened, why) = match opened {
            Ok(opened) => (opened, None),
            Err(Unusable { why, damaged }) => {
                let aside = if damaged {
                    set_aside(path, &*clock)
                } else {
                    String::new()
                };
                (
                    Opened {
                        conn: memory().expect("SQLite opens in memory"),
                        replaced_at: None,
                        fix_runs: Vec::new(),
                    },
                    Some(format!(
                        "{STORE_FILE} can't be opened ({why}); this run's diagnostics are kept \
                         in memory{aside}"
                    )),
                )
            }
        };
        let Opened {
            conn,
            replaced_at,
            fix_runs,
        } = opened;
        // `events` is AUTOINCREMENT: a new row's id is above every id the table ever gave, so
        // above this one, even once the writer's first prune (after this) has emptied the table.
        let highest: i64 = conn
            .query_row("SELECT COALESCE(MAX(id), 0) FROM events", [], |r| r.get(0))
            .unwrap_or(0);
        // The highest id it ever gave (none yet: no row).
        let given: i64 = conn
            .query_row(
                "SELECT seq FROM sqlite_sequence WHERE name = 'events'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let run_from = highest.max(given) + 1;
        let reader = why.is_none().then(|| open_reader(path)).flatten();
        let shared = Arc::new(Shared {
            conn: Mutex::new(Some(conn)),
            reader: Mutex::new(reader),
            lines: Mutex::new(Vec::with_capacity(BATCH_ROWS)),
            file: why.is_none().then(|| path.to_path_buf()),
            writer_gone: AtomicBool::new(false),
            memory_only: AtomicBool::new(false),
            failed_writes: AtomicU64::new(0),
            incident_events: AtomicU64::new(0),
            incident_logs: AtomicU64::new(0),
            unavailable: Mutex::new(Unavailable::default()),
            scrub: Mutex::new(None),
            forgotten: Mutex::new(Vec::new()),
        });
        if let Some(why) = why {
            shared.failed_writes.fetch_add(1, Ordering::SeqCst);
            shared.went_to_memory(why);
        }
        let (tx, rx) = mpsc::channel();
        let writer = {
            let shared = shared.clone();
            let clock = clock.clone();
            std::thread::Builder::new()
                .name("diagnostics-store".into())
                .spawn(move || {
                    let _gone = WriterGone(&shared);
                    write_loop(&shared, &rx, clock.as_ref());
                })
                .expect("the diagnostics store's writer starts")
        };
        Store {
            shared,
            tx,
            clock,
            writer: Mutex::new(Some(writer)),
            path: path.to_path_buf(),
            run_from,
            env_key: std::sync::OnceLock::new(),
            replaced_at,
            fix_runs: Mutex::new(fix_runs),
        }
    }

    /// This install's key for the environment records' HMACs (module docs): read from `meta`
    /// the first time it is asked for in a run, or made at random and kept there. A store that
    /// can't keep it or read it (in memory, closed, or a failed read) has one for this run. It
    /// may wait for the writer: on the runtime, ask it with `spawn_blocking`.
    pub fn env_key(&self) -> [u8; 32] {
        *self
            .env_key
            .get_or_init(|| match self.shared.conn().as_ref() {
                Some(conn) => env_key_of(conn),
                None => new_env_key().0,
            })
    }

    /// When this file replaced an earlier one, damaged or gone (module docs), ms since the Unix
    /// epoch; `None` when it is the first, or the store is in memory. Read at the open, so a
    /// failed read is a file that can't be opened and never looks like a first file.
    pub fn replaced_at(&self) -> Option<i64> {
        self.replaced_at
    }

    /// Queues `batch` for the writer; never waits.
    pub fn write(&self, batch: Vec<Row>) {
        if !batch.is_empty() {
            let _ = self.tx.send(Command::Rows(batch));
        }
    }

    /// Waits until every row queued before it is committed.
    pub fn flush(&self) {
        let (done, wait) = mpsc::channel();
        if self.tx.send(Command::Flush(done)).is_ok() {
            let _ = wait.recv();
        }
    }

    /// The keys of the closed findings the pruning removed since this was last asked: they go
    /// from memory too.
    pub(crate) fn take_forgotten(&self) -> Vec<String> {
        std::mem::take(
            &mut *self
                .shared
                .forgotten
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }

    /// Prunes as of `now`, which is taken as right (module docs), after every row queued before
    /// it is committed, and waits for it.
    pub fn prune(&self, now: SystemTime) {
        let (done, wait) = mpsc::channel();
        if self.tx.send(Command::Prune(ms(now), done)).is_ok() {
            let _ = wait.recv();
        }
    }

    /// The bytes of the file's pages in use (the page size times the pages not on the free
    /// list), what [`STORE_CAP`] caps.
    pub fn bytes(&self) -> u64 {
        let guard = self.shared.reads();
        guard
            .as_ref()
            .and_then(|c| used_bytes(c).ok())
            .map_or(0, |b| u64::try_from(b).unwrap_or(0))
    }

    /// The pinned evidence committed as of `now` (module docs), in bytes as [`PINNED_CAP`]
    /// counts them, the incidents' events and log lines as of their last pruning; 0 when it
    /// can't be read.
    pub fn pinned_bytes(&self, now: SystemTime) -> u64 {
        let fixed = ms(now).saturating_sub(ms_of(PINNED_AFTER_FIX));
        let guard = self.shared.reads();
        let rows = guard
            .as_ref()
            .and_then(|c| pinned_occurrence_bytes(c, fixed).ok())
            .map_or(0, |b| u64::try_from(b).unwrap_or(0));
        rows + self.shared.incident_events.load(Ordering::SeqCst)
            + self.shared.incident_logs.load(Ordering::SeqCst)
    }

    /// The times (Unix ms, ascending) of the pinned occurrences committed as of `now`, and the
    /// bytes they and their events leave of [`PINNED_CAP`] for their log lines; `None` while the
    /// store can't be read, or `now` may be a wrong clock's (module docs).
    pub(super) fn incident_evidence(&self, now: SystemTime) -> Option<(Vec<i64>, u64)> {
        let fixed = ms(now).saturating_sub(ms_of(PINNED_AFTER_FIX));
        let logs = self.shared.incident_logs.load(Ordering::SeqCst);
        let others = self.pinned_bytes(now).saturating_sub(logs);
        let guard = self.shared.reads();
        let conn = guard.as_ref()?;
        if !clock_settled(conn, ms(now)).ok()? {
            return None;
        }
        let times = pinned_times(conn, fixed).ok()?;
        Some((times, PINNED_CAP.saturating_sub(others)))
    }

    /// The incidents' log lines kept now take `bytes` ([`super::kept_logs`]).
    pub(super) fn set_kept_logs(&self, bytes: u64) {
        self.shared.incident_logs.store(bytes, Ordering::SeqCst);
    }

    /// Whether the store keeps this run's rows in memory only (module docs).
    pub fn is_memory_only(&self) -> bool {
        self.shared.memory_only.load(Ordering::SeqCst)
    }

    /// How many writes didn't reach the file this run: a failed open, each batch or prune that
    /// failed on the file, and each batch kept in memory after that.
    pub fn failed_writes(&self) -> u64 {
        self.shared.failed_writes.load(Ordering::SeqCst)
    }

    /// Sets what the writer makes of each batch of events' lines before it keeps them (module
    /// docs): every event the sink takes from now on goes through it.
    pub fn set_event_scrub(&self, scrub: EventScrub) {
        *self
            .shared
            .scrub
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(scrub);
    }

    /// Sets the hook that raises `diagnostics.store_unavailable`; it is called once per run,
    /// with why, at once if the store is already in memory.
    pub fn set_unavailable_hook(&self, hook: UnavailableHook) {
        let raise = {
            let mut u = self.shared.unavailable();
            if u.raised {
                return;
            }
            u.hook = Some(hook);
            u.take_raise()
        };
        if let Some((hook, why)) = raise {
            hook(&why);
        }
    }

    /// The sink the event bus hands each published event to (`EventBus::set_sink`): it queues
    /// the event for the writer and never waits.
    pub fn event_sink(&self) -> Arc<dyn EventSink> {
        Arc::new(StoreSink {
            shared: self.shared.clone(),
            tx: self.tx.clone(),
            clock: self.clock.clone(),
        })
    }

    /// The newest `n` error outcomes committed, oldest first.
    pub(crate) fn recent_errors(&self, n: usize) -> Vec<ErrorRow> {
        let guard = self.shared.reads();
        let Some(conn) = guard.as_ref() else {
            return Vec::new();
        };
        let rows = conn
            .prepare_cached(
                "SELECT at, code, tool, job_id, message FROM errors ORDER BY id DESC LIMIT ?1",
            )
            .and_then(|mut stmt| {
                stmt.query_map([i64::try_from(n).unwrap_or(i64::MAX)], |r| {
                    Ok(ErrorRow {
                        at_ms: r.get(0)?,
                        code: r.get(1)?,
                        tool: r.get(2)?,
                        job_id: r.get(3)?,
                        message: r.get(4)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
            });
        let mut rows = rows.unwrap_or_default();
        rows.reverse();
        rows
    }

    /// The row id of the first event this run of the store keeps: every event of an earlier
    /// run has a lower one.
    pub fn run_from(&self) -> i64 {
        self.run_from
    }

    /// The newest `limit` events committed whose row id is below `before` (when given), of
    /// `topics` (when given), that `keep` keeps (and maps), oldest first. Rows are read newest
    /// first and only as far as `limit` kept ones: one query for every topic, or one per topic
    /// of `topics` on `events_topic`, merged by id, so no read sorts what it skips. `keep` ends
    /// the read, its row left out, by breaking.
    pub fn events<T>(
        &self,
        before: Option<i64>,
        topics: Option<&[String]>,
        limit: usize,
        mut keep: impl FnMut(StoredEvent) -> ControlFlow<(), Option<T>>,
    ) -> Vec<T> {
        let guard = self.shared.reads();
        let Some(conn) = guard.as_ref() else {
            return Vec::new();
        };
        let before = before.unwrap_or(i64::MAX);
        let mut read = || -> rusqlite::Result<Vec<T>> {
            let mut topics: Option<Vec<&String>> = topics.map(|t| t.iter().collect());
            if let Some(t) = &mut topics {
                t.sort();
                t.dedup();
            }
            let mut statements = Vec::new();
            match &topics {
                None => statements.push(conn.prepare(EVENTS_NEWEST)?),
                Some(t) => {
                    for _ in t.iter() {
                        statements.push(conn.prepare(EVENTS_NEWEST_OF_TOPIC)?);
                    }
                }
            }
            let mut streams = Vec::with_capacity(statements.len());
            for (i, statement) in statements.iter_mut().enumerate() {
                streams.push(match &topics {
                    None => statement.query(params![before])?,
                    Some(t) => statement.query(params![t[i], before])?,
                });
            }
            let mut heads = Vec::with_capacity(streams.len());
            for stream in &mut streams {
                heads.push(next_stored(stream)?);
            }
            let mut kept = Vec::new();
            while kept.len() < limit {
                let newest = heads
                    .iter()
                    .enumerate()
                    .filter_map(|(i, h)| h.as_ref().map(|e| (e.id, i)))
                    .max();
                let Some((_, i)) = newest else { break };
                let event = heads[i].take().expect("the newest head is there");
                heads[i] = next_stored(&mut streams[i])?;
                match keep(event) {
                    ControlFlow::Continue(event) => kept.extend(event),
                    ControlFlow::Break(()) => break,
                }
            }
            Ok(kept)
        };
        let mut rows = read().unwrap_or_default();
        rows.reverse();
        rows
    }

    /// Every finding committed.
    pub(crate) fn findings(&self) -> Vec<FindingRow> {
        let guard = self.shared.reads();
        let Some(conn) = guard.as_ref() else {
            return Vec::new();
        };
        conn.prepare_cached(
            "SELECT key, id, code, place, state, first_at, last_at, occurrences, \
             verified_fixed_at, snoozed_until, claim, came_back_after, ops, dismissed_at, notified \
             FROM findings",
        )
        .and_then(|mut stmt| {
            stmt.query_map([], |r| {
                Ok(FindingRow {
                    key: r.get(0)?,
                    id: r.get(1)?,
                    code: r.get(2)?,
                    place: r.get(3)?,
                    state: r.get(4)?,
                    first_at_ms: r.get(5)?,
                    last_at_ms: r.get(6)?,
                    occurrences: u64::try_from(r.get::<_, i64>(7)?).unwrap_or(0),
                    verified_fixed_at_ms: r.get(8)?,
                    snoozed_until_ms: r.get(9)?,
                    claim: r.get(10)?,
                    came_back_after: r.get(11)?,
                    ops: r.get(12)?,
                    dismissed_at_ms: r.get(13)?,
                    notified: r.get(14)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
        })
        .unwrap_or_default()
    }

    /// Every finding's operation keys committed (module docs).
    pub(crate) fn finding_keys(&self) -> Vec<KeyRow> {
        let guard = self.shared.reads();
        let Some(conn) = guard.as_ref() else {
            return Vec::new();
        };
        conn.prepare_cached("SELECT finding, op_key, last_at, runs FROM finding_keys")
            .and_then(|mut stmt| {
                stmt.query_map([], |r| {
                    Ok(KeyRow {
                        finding: r.get(0)?,
                        op_key: r.get(1)?,
                        last_at_ms: r.get(2)?,
                        runs: r
                            .get::<_, Option<i64>>(3)?
                            .map(|n| u64::try_from(n).unwrap_or(0)),
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
            })
            .unwrap_or_default()
    }

    /// Every heartbeat committed.
    pub(crate) fn heartbeats(&self) -> Vec<HeartbeatRow> {
        let guard = self.shared.conn();
        let Some(conn) = guard.as_ref() else {
            return Vec::new();
        };
        conn.prepare_cached("SELECT id, last_run, interval_s FROM heartbeats")
            .and_then(|mut stmt| {
                stmt.query_map([], |r| {
                    Ok(HeartbeatRow {
                        id: r.get(0)?,
                        last_run_ms: r.get(1)?,
                        interval_s: u64::try_from(r.get::<_, i64>(2)?).unwrap_or(0),
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
            })
            .unwrap_or_default()
    }

    /// The fix runs the file held at the open, oldest first; the second call gives none.
    pub(crate) fn take_fix_runs(&self) -> Vec<FixRunRow> {
        std::mem::take(&mut *self.fix_runs.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The newest `n` occurrence rows committed of the finding whose key is `key`, oldest
    /// first, and how many it has in all.
    pub(crate) fn occurrences(&self, key: &str, n: usize) -> (Vec<OccurrenceRow>, u64) {
        let guard = self.shared.reads();
        let Some(conn) = guard.as_ref() else {
            return (Vec::new(), 0);
        };
        let all: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM occurrences WHERE finding = ?1",
                [key],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let rows = conn
            .prepare_cached(
                "SELECT finding, at, seq, message, data, env_record, span, repeats, run \
                 FROM occurrences WHERE finding = ?1 ORDER BY at DESC, seq DESC LIMIT ?2",
            )
            .and_then(|mut stmt| {
                stmt.query_map(params![key, i64::try_from(n).unwrap_or(i64::MAX)], |r| {
                    Ok(OccurrenceRow {
                        finding: r.get(0)?,
                        at_ms: r.get(1)?,
                        seq: u64::try_from(r.get::<_, i64>(2)?).unwrap_or(0),
                        message: r.get(3)?,
                        data: r.get(4)?,
                        env_record: r.get(5)?,
                        span: r.get(6)?,
                        repeats: u64::try_from(r.get::<_, i64>(7)?).unwrap_or(0),
                        run: r.get(8)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
            });
        let mut rows = rows.unwrap_or_default();
        rows.reverse();
        (rows, u64::try_from(all).unwrap_or(0))
    }

    /// The distinct environment-record hashes of the committed occurrence rows of the finding
    /// whose key is `key`, the one last used newest first (known issues, [`super::known`]).
    pub(crate) fn env_record_hashes(&self, key: &str) -> Vec<String> {
        let guard = self.shared.reads();
        let Some(conn) = guard.as_ref() else {
            return Vec::new();
        };
        conn.prepare_cached(
            "SELECT env_record FROM occurrences WHERE finding = ?1 AND env_record IS NOT NULL \
             GROUP BY env_record ORDER BY MAX(at) DESC, MAX(seq) DESC",
        )
        .and_then(|mut stmt| {
            stmt.query_map([key], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<String>>>()
        })
        .unwrap_or_default()
    }

    /// The environment record committed with hash `hash`, as JSON.
    pub(crate) fn env_record(&self, hash: &str) -> Option<String> {
        let guard = self.shared.reads();
        let conn = guard.as_ref()?;
        conn.prepare_cached("SELECT record FROM env_records WHERE hash = ?1")
            .and_then(|mut stmt| stmt.query_row([hash], |r| r.get(0)).optional())
            .ok()
            .flatten()
    }

    /// The committed occurrence rows of the finding whose key is `key`, grouped by the
    /// environment record they happened under (`None`: no record): each with the newest row's
    /// time (claims from commits, [`super::Diagnostics::claim_from_build`]).
    pub(crate) fn occurrences_by_record(&self, key: &str) -> Vec<(Option<String>, i64)> {
        let guard = self.shared.reads();
        let Some(conn) = guard.as_ref() else {
            return Vec::new();
        };
        conn.prepare_cached(
            "SELECT env_record, MAX(at) FROM occurrences WHERE finding = ?1 GROUP BY env_record",
        )
        .and_then(|mut stmt| {
            stmt.query_map([key], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .unwrap_or_default()
    }

    /// Every run committed, oldest first.
    pub fn runs(&self) -> Vec<RunRow> {
        let guard = self.shared.reads();
        let Some(conn) = guard.as_ref() else {
            return Vec::new();
        };
        conn.prepare_cached(&format!(
            "SELECT {RUN_COLUMNS} FROM runs ORDER BY started, id"
        ))
        .and_then(|mut stmt| {
            stmt.query_map([], run_row)?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .unwrap_or_default()
    }

    /// What "what changed" compares for the committed finding of key `key` and id `id`
    /// ([`super::envrecord`]); `None` when none of its occurrences is kept.
    pub(crate) fn changed_runs(&self, key: &str, id: &str) -> Option<ChangedRuns> {
        let guard = self.shared.reads();
        let conn = guard.as_ref()?;
        let (run, record): (Option<i64>, Option<String>) = conn
            .query_row(
                "SELECT run, env_record FROM occurrences WHERE finding = ?1 \
                 ORDER BY at, seq, id LIMIT 1",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .ok()
            .flatten()?;
        let by_id = |id: i64| {
            conn.query_row(
                &format!("SELECT {RUN_COLUMNS} FROM runs WHERE id = ?1"),
                [id],
                run_row,
            )
            .optional()
            .ok()
            .flatten()
        };
        let first = run.and_then(by_id);
        let base: Option<i64> = first.as_ref().and_then(|_| {
            conn.query_row(
                &format!("SELECT {}", base_run("?1", "?2")),
                [key, id],
                |r| r.get(0),
            )
            .ok()
            .flatten()
        });
        Some(ChangedRuns {
            record,
            first,
            base: base.and_then(by_id),
        })
    }

    /// How many environment records are committed.
    pub fn env_record_count(&self) -> u64 {
        let guard = self.shared.reads();
        guard
            .as_ref()
            .and_then(|c| {
                c.query_row("SELECT COUNT(*) FROM env_records", [], |r| {
                    r.get::<_, i64>(0)
                })
                .ok()
            })
            .map_or(0, |n| u64::try_from(n).unwrap_or(0))
    }

    /// Commits what is queued, closes the file and stops the writer (at the core's shutdown,
    /// and on drop). Rows queued later are dropped.
    pub fn close(&self) {
        let writer = self
            .writer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(writer) = writer {
            let _ = self.tx.send(Command::Close);
            // On the writer's own thread (its hook dropped the last handle), it stops by itself
            // after this command.
            if writer.thread().id() != std::thread::current().id() {
                let _ = writer.join();
            }
        }
        // A writer that stopped on its own (a panic) left it open.
        self.shared.close_reader();
    }
}

/// Marks the writer stopped when its thread ends, however it ends, and lets its queue go.
struct WriterGone<'a>(&'a Shared);

impl Drop for WriterGone<'_> {
    fn drop(&mut self) {
        let mut lines = self.0.lines();
        self.0.writer_gone.store(true, Ordering::SeqCst);
        lines.clear();
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.close();
    }
}

/// [`Store::event_sink`].
struct StoreSink {
    shared: Arc<Shared>,
    tx: Sender<Command>,
    clock: Arc<dyn Clock>,
}

impl EventSink for StoreSink {
    /// `true` for a leave-out too (module docs): the event log doesn't keep it by design.
    fn published(
        &self,
        topic: &Arc<str>,
        seq: u64,
        kind: Option<&str>,
        left_out: bool,
        line: &Arc<str>,
    ) -> bool {
        if left_out {
            return true;
        }
        let at_ms = ms(self.clock.utc_now());
        let queued = {
            let mut lines = self.shared.lines();
            // Under the buffer's lock: the writer stops taking events under it, then commits
            // what the buffer holds, so an event taken here is always committed.
            if self.shared.writer_gone.load(Ordering::SeqCst) || lines.len() >= MAX_QUEUED_EVENTS {
                return false;
            }
            lines.push(Line {
                at_ms,
                topic: topic.clone(),
                seq,
                kind: kind.map(str::to_owned),
                line: line.clone(),
            });
            lines.len()
        };
        if queued == 1 || queued == BATCH_ROWS {
            let _ = self.tx.send(Command::Lines);
        }
        true
    }
}

/// A new in-memory store with the current tables.
fn memory() -> rusqlite::Result<Connection> {
    let conn = Connection::open_in_memory()?;
    create(&conn)?;
    Ok(conn)
}

fn create(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(SCHEMA_V1)?;
    conn.pragma_update(None, "user_version", USER_VERSION)
}

/// A new in-memory store holding what the file at `file` holds: each table that can be read,
/// the others empty (module docs).
fn memory_from(file: Option<&Path>) -> rusqlite::Result<Connection> {
    let conn = memory()?;
    if let Some(file) = file
        && let Err(e) = copy_into(&conn, file)
    {
        // Part of the store's fall to memory, which is a finding of its own.
        tracing::info!(error = %e, "{STORE_FILE} can't be read into memory");
    }
    Ok(conn)
}

/// Copies every table of the file at `file` into `conn`'s, each by itself: one that can't be
/// read (a damaged page) stays empty.
fn copy_into(conn: &Connection, file: &Path) -> rusqlite::Result<()> {
    let name = file
        .to_str()
        .ok_or_else(|| rusqlite::Error::InvalidPath(file.to_path_buf()))?;
    conn.execute("ATTACH DATABASE ?1 AS disk", [name])?;
    for table in TABLES {
        if let Err(e) = conn.execute(
            &format!("INSERT INTO main.{table} SELECT * FROM disk.{table}"),
            [],
        ) {
            tracing::info!(table, error = %e, "a table of {STORE_FILE} can't be read");
        }
    }
    // The ids the file gave, so the copy never gives one again (an emptied table's too). When
    // they can't be read, SQLite goes on from the highest id of the rows copied.
    if let Err(e) = conn.execute_batch(
        "DELETE FROM main.sqlite_sequence; \
         INSERT INTO main.sqlite_sequence SELECT * FROM disk.sqlite_sequence;",
    ) {
        tracing::info!(error = %e, "the last ids of {STORE_FILE} can't be read");
    }
    // Whatever failed: a file that is still attached can't be set aside.
    conn.execute("DETACH DATABASE disk", []).map(|_| ())
}

/// Why the file can't be used ([`open_file`]).
struct Unusable {
    why: String,
    /// It isn't a database, or is malformed: it is set aside (module docs).
    damaged: bool,
}

impl From<rusqlite::Error> for Unusable {
    fn from(e: rusqlite::Error) -> Unusable {
        Unusable {
            damaged: is_damaged(&e),
            why: e.to_string(),
        }
    }
}

impl From<String> for Unusable {
    fn from(why: String) -> Unusable {
        Unusable {
            why,
            damaged: false,
        }
    }
}

impl Unusable {
    /// `e`, met while `doing`.
    fn at(doing: &str, e: &rusqlite::Error) -> Unusable {
        Unusable {
            damaged: is_damaged(e),
            why: format!("{doing}: {e}"),
        }
    }
}

/// Whether `e` says the file isn't a database (`SQLITE_NOTADB`) or is malformed
/// (`SQLITE_CORRUPT`).
fn is_damaged(e: &rusqlite::Error) -> bool {
    matches!(
        e.sqlite_error_code(),
        Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
    )
}

/// Sets the damaged file at `path`, which no connection holds, aside (module docs); what it
/// returns ends the reason the store is in memory with where the file went.
fn set_aside(path: &Path, clock: &dyn Clock) -> String {
    let stamp = lil_schema::time::compact(ms(clock.utc_now()).div_euclid(1000));
    match fsops::set_aside_db(path, &stamp) {
        Ok(_) => format!(
            ". The file is damaged, so it was set aside in its folder as \
             {STORE_FILE}.damaged-{stamp}, and the next start makes a new one"
        ),
        Err(e) => {
            tracing::info!(error = %e, "the damaged {STORE_FILE} can't be set aside");
            format!(
                ". The file is damaged and can't be set aside ({})",
                e.kind()
            )
        }
    }
}

/// What [`open_file`] gives: the file's connection, and what recovery must know for certain,
/// read with the open's own checks.
struct Opened {
    conn: Connection,
    replaced_at: Option<i64>,
    fix_runs: Vec<FixRunRow>,
}

/// The file at `path`, opened at `now_ms`, migrated forward and checked; `Err` says why it can't
/// be used. A file made now though the suite was `used_before` replaces an earlier one
/// ([`Store::replaced_at`]).
fn open_file(path: &Path, now_ms: i64, used_before: bool) -> Result<Opened, Unusable> {
    if let Some(parent) = path.parent() {
        fsops::ensure_dir(parent).map_err(|e| format!("its folder can't be made: {e}"))?;
    }
    let mut conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    // SQLite opens a write-protected file read-only rather than failing.
    if conn.is_readonly(rusqlite::MAIN_DB)? {
        return Err("the file is read-only".to_string().into());
    }
    conn.busy_timeout(BUSY_TIMEOUT)?;
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version > USER_VERSION {
        return Err(
            format!("user_version {version} is newer than this core's {USER_VERSION}").into(),
        );
    }
    let tables: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'",
        [],
        |r| r.get(0),
    )?;
    let fresh = version == 0 && tables == 0;
    if fresh {
        // Only an empty file takes a new vacuum mode without a VACUUM.
        conn.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
    }
    let _mode: String = conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    if version < USER_VERSION {
        if !fresh {
            copy_before_migration(&conn, path, version)?;
        }
        migrate(&mut conn, version, (fresh && used_before).then_some(now_ms))?;
        let vacuum: i64 = conn.pragma_query_value(None, "auto_vacuum", |r| r.get(0))?;
        if vacuum != 2 {
            // An older file takes the vacuum mode of a new one with a VACUUM.
            conn.execute_batch("PRAGMA auto_vacuum = INCREMENTAL; VACUUM;")
                .map_err(|e| Unusable::at("the vacuum after the migration failed", &e))?;
        }
    }
    let in_table = |table: &str, e: &rusqlite::Error| Unusable::at(&format!("table {table}"), e);
    for table in TABLES {
        conn.prepare(&format!("SELECT * FROM {table} LIMIT 0"))
            .map_err(|e| in_table(table, &e))?;
    }
    // A file an earlier build of version 1 made may lack a later column: it isn't used.
    for (table, columns) in CHECKED_COLUMNS {
        conn.prepare(&format!("SELECT {columns} FROM {table} LIMIT 0"))
            .map_err(|e| in_table(table, &e))?;
    }
    // What a start loads whole: a damaged page there would read as no findings.
    for table in LOADED {
        read_whole(&conn, table).map_err(|e| in_table(table, &e))?;
    }
    let fix_runs = read_fix_runs(&conn).map_err(|e| Unusable {
        // An error that isn't SQLite's is about a value (module docs, "A damaged file").
        damaged: is_damaged(&e) || e.sqlite_error_code().is_none(),
        ..in_table("fix_runs", &e)
    })?;
    let replaced_at = read_replaced_at(&conn, now_ms).map_err(|e| in_table("meta", &e))?;
    Ok(Opened {
        conn,
        replaced_at,
        fix_runs,
    })
}

/// `replaced_at` as of `now_ms`, written again as `now_ms` where it can't be right (module docs).
fn read_replaced_at(conn: &Connection, now_ms: i64) -> rusqlite::Result<Option<i64>> {
    let kept: Option<Option<i64>> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'replaced_at'",
            [],
            |r| Ok(r.get_ref(0)?.as_str().ok().and_then(|at| at.parse().ok())),
        )
        .optional()?;
    match kept {
        None => return Ok(None),
        Some(Some(at)) if at <= now_ms || !clock_settled(conn, now_ms)? => return Ok(Some(at)),
        Some(_) => {}
    }
    conn.execute(
        "UPDATE meta SET value = ?1 WHERE key = 'replaced_at'",
        [now_ms.to_string()],
    )?;
    Ok(Some(now_ms))
}

/// Every fix run, oldest first; a value one can't have is an error.
fn read_fix_runs(conn: &Connection) -> rusqlite::Result<Vec<FixRunRow>> {
    let wrong = |column: usize, why: String| {
        rusqlite::Error::FromSqlConversionFailure(column, rusqlite::types::Type::Text, why.into())
    };
    conn.prepare("SELECT id, finding, fix, at, result, undo FROM fix_runs ORDER BY at, id")?
        .query_map([], |r| {
            let run = FixRunRow {
                id: r.get(0)?,
                finding: r.get(1)?,
                fix: r.get(2)?,
                at_ms: r.get(3)?,
                result: r.get(4)?,
                undo: r.get(5)?,
            };
            if !matches!(run.result.as_str(), "done" | "failed" | "undone") {
                return Err(wrong(4, "no result of a fix run".to_string()));
            }
            if let Some(undo) = &run.undo {
                serde_json::from_str::<serde::de::IgnoredAny>(undo)
                    .map_err(|e| wrong(5, e.to_string()))?;
            }
            Ok(run)
        })?
        .collect()
}

/// The tables a start reads whole, with [`read_fix_runs`]: Diagnostics' own state, and `meta`
/// with the install's key.
const LOADED: [&str; 4] = ["findings", "finding_keys", "heartbeats", "meta"];

/// Reads every value of `table`.
fn read_whole(conn: &Connection, table: &str) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare(&format!("SELECT * FROM {table}"))?;
    let columns = stmt.column_count();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        for i in 0..columns {
            row.get_ref(i)?;
        }
    }
    Ok(())
}

/// `diagnostics.db.v<version>` beside `path`, the copy made before a migration.
pub fn migration_copy(path: &Path, version: i64) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(format!(".v{version}"));
    PathBuf::from(name)
}

/// Copies the file, at `version`, with `VACUUM INTO` (module docs): into `<copy>.part`, which
/// `VACUUM INTO` neither flushes nor removes when it is interrupted, and from there whole.
fn copy_before_migration(conn: &Connection, path: &Path, version: i64) -> Result<(), Unusable> {
    let copy = migration_copy(path, version);
    if copy
        .try_exists()
        .map_err(|e| format!("cannot look at the copy: {e}"))?
    {
        // A copy of this version was made by an earlier attempt: it is kept as it is.
        return Ok(());
    }
    let failed = |e: std::io::Error| format!("the copy before the migration failed: {e}");
    let mut part = copy.clone().into_os_string();
    part.push(".part");
    let part = PathBuf::from(part);
    if part.try_exists().map_err(failed)? {
        fsops::remove_file(&part).map_err(failed)?;
    }
    let target = part
        .to_str()
        .ok_or_else(|| "the copy's path isn't Unicode".to_string())?;
    conn.execute("VACUUM INTO ?1", [target])
        .map_err(|e| Unusable::at("the copy before the migration failed", &e))?;
    fsops::move_new_flushed(&part, &copy).map_err(failed)?;
    Ok(())
}

/// Brings `conn` from `from` to [`USER_VERSION`], each step and its `user_version` in one
/// transaction; a new file's first step keeps `replaces` in it too ([`Store::replaced_at`]), so
/// a file with its tables always has it.
fn migrate(conn: &mut Connection, from: i64, mut replaces: Option<i64>) -> Result<(), Unusable> {
    for version in from..USER_VERSION {
        let step = usize::try_from(version)
            .ok()
            .and_then(|v| MIGRATIONS.get(v))
            .ok_or_else(|| format!("no migration from user_version {version}"))?;
        let tx = conn.transaction()?;
        tx.execute_batch(step)
            .and_then(|()| match replaces.take() {
                Some(at) => {
                    let keep = "INSERT INTO meta (key, value) VALUES ('replaced_at', ?1)";
                    tx.execute(keep, [at.to_string()]).map(drop)
                }
                None => Ok(()),
            })
            .and_then(|()| tx.pragma_update(None, "user_version", version + 1))
            .and_then(|()| tx.commit())
            .map_err(|e| {
                Unusable::at(
                    &format!("the migration from user_version {version} failed"),
                    &e,
                )
            })?;
    }
    Ok(())
}

/// The bytes of the pages in use.
fn used_bytes(conn: &Connection) -> rusqlite::Result<i64> {
    let pages: i64 = conn.pragma_query_value(None, "page_count", |r| r.get(0))?;
    let free: i64 = conn.pragma_query_value(None, "freelist_count", |r| r.get(0))?;
    let size: i64 = conn.pragma_query_value(None, "page_size", |r| r.get(0))?;
    Ok((pages - free) * size)
}

/// The writer (module docs).
fn write_loop(shared: &Shared, rx: &Receiver<Command>, clock: &dyn Clock) {
    run(shared, clock, |conn| {
        prune(shared, conn, ms(clock.utc_now()), false)
    });
    let mut pending: Vec<Row> = Vec::new();
    let mut batch_due: Option<Instant> = None;
    let mut prune_due = clock.monotonic() + PRUNE_EVERY;
    loop {
        let to_prune = prune_due.saturating_sub(clock.monotonic());
        let wait = batch_due.map_or(to_prune, |due| {
            due.saturating_duration_since(Instant::now()).min(to_prune)
        });
        let command = rx.recv_timeout(wait);
        // The hourly prune, by the clock, before the command: a flush that woke the writer
        // past the hour answers after it.
        if clock.monotonic() >= prune_due {
            run(shared, clock, |conn| {
                prune(shared, conn, ms(clock.utc_now()), false)
            });
            prune_due = clock.monotonic() + PRUNE_EVERY;
        }
        match command {
            Ok(Command::Rows(rows)) => {
                batch_due.get_or_insert_with(|| Instant::now() + BATCH_EVERY);
                pending.extend(rows);
            }
            Ok(Command::Lines) => {
                batch_due.get_or_insert_with(|| Instant::now() + BATCH_EVERY);
            }
            Ok(Command::Flush(done)) => {
                commit(shared, clock, &mut pending, &mut batch_due);
                let _ = done.send(());
            }
            Ok(Command::Prune(now_ms, done)) => {
                commit(shared, clock, &mut pending, &mut batch_due);
                run(shared, clock, |conn| prune(shared, conn, now_ms, true));
                let _ = done.send(());
            }
            Ok(Command::Close) | Err(RecvTimeoutError::Disconnected) => {
                // No event is taken after this, and every one taken before it is in the buffer
                // the last commit takes (module docs).
                {
                    let _lines = shared.lines();
                    shared.writer_gone.store(true, Ordering::SeqCst);
                }
                commit(shared, clock, &mut pending, &mut batch_due);
                shared.close_reader();
                if let Some(conn) = shared.conn().take() {
                    let _ = conn.close();
                }
                return;
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        let now = Instant::now();
        let waiting = pending.len() + shared.lines().len();
        if waiting >= BATCH_ROWS || batch_due.is_some_and(|due| due <= now) {
            commit(shared, clock, &mut pending, &mut batch_due);
        }
    }
}

/// Commits the pending rows, and the events the sink queued, in one transaction (module docs:
/// a failure moves the store to memory with them).
fn commit(
    shared: &Shared,
    clock: &dyn Clock,
    pending: &mut Vec<Row>,
    batch_due: &mut Option<Instant>,
) {
    *batch_due = None;
    let lines = std::mem::replace(&mut *shared.lines(), Vec::with_capacity(BATCH_ROWS));
    let texts: Vec<String> = {
        let scrub = shared.scrub.lock().unwrap_or_else(PoisonError::into_inner);
        let given: Vec<Arc<str>> = lines.iter().map(|l| l.line.clone()).collect();
        match scrub.as_ref() {
            Some(scrub) if !given.is_empty() => scrub(&given),
            _ => given.iter().map(ToString::to_string).collect(),
        }
    };
    let mut rows = std::mem::take(pending);
    rows.extend(lines.into_iter().zip(texts).map(|(l, text)| {
        Row::Event(EventRow {
            at_ms: l.at_ms,
            topic: l.topic.to_string(),
            seq: l.seq,
            kind: l.kind,
            data: text,
        })
    }));
    if rows.is_empty() {
        return;
    }
    let in_memory = shared.memory_only.load(Ordering::SeqCst);
    run(shared, clock, |conn| insert(conn, &rows));
    if in_memory {
        // A batch that couldn't go to the file (module docs).
        shared.failed_writes.fetch_add(1, Ordering::SeqCst);
    }
}

/// Runs `step` on the store's connection. When it fails on the file, the failure is counted,
/// the store moves to memory with a copy of the file's rows, and `step` runs again there (a
/// step that fails in memory too is given up). A file it finds damaged is set aside (module
/// docs).
fn run(shared: &Shared, clock: &dyn Clock, step: impl Fn(&mut Connection) -> rusqlite::Result<()>) {
    let failed = {
        let mut guard = shared.conn();
        let Some(conn) = guard.as_mut() else {
            return;
        };
        match step(conn) {
            Ok(()) => None,
            // Memory itself failed: there is nothing more to fall back to.
            Err(_) if shared.memory_only.load(Ordering::SeqCst) => None,
            Err(e) => {
                shared.failed_writes.fetch_add(1, Ordering::SeqCst);
                match memory_from(shared.file.as_deref()) {
                    Ok(mut fresh) => {
                        let _ = step(&mut fresh);
                        if let Some(old) = guard.replace(fresh) {
                            let _ = old.close();
                        }
                    }
                    Err(_) => {
                        guard.take();
                    }
                }
                Some(e)
            }
        }
    };
    if let Some(e) = failed {
        // Both connections are closed before the file is moved.
        shared.memory_only.store(true, Ordering::SeqCst);
        shared.close_reader();
        let aside = match &shared.file {
            Some(file) if is_damaged(&e) => set_aside(file, clock),
            _ => String::new(),
        };
        shared.went_to_memory(format!(
            "a write to {STORE_FILE} failed ({e}); this run's diagnostics are kept in \
             memory{aside}"
        ));
    }
}

fn insert(conn: &mut Connection, rows: &[Row]) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    for row in rows {
        match row {
            Row::Error(r) => {
                tx.prepare_cached(
                    "INSERT INTO errors (at, code, tool, job_id, message) \
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                )?
                .execute(params![r.at_ms, r.code, r.tool, r.job_id, r.message])?;
            }
            Row::Event(r) => {
                tx.prepare_cached(
                    "INSERT INTO events (at, topic, seq, kind, data) VALUES (?1, ?2, ?3, ?4, ?5)",
                )?
                .execute(params![
                    r.at_ms,
                    r.topic,
                    i64::try_from(r.seq).unwrap_or(i64::MAX),
                    r.kind,
                    r.data
                ])?;
            }
            Row::Finding(r) => {
                tx.prepare_cached(
                    "INSERT OR REPLACE INTO findings (key, id, code, place, state, first_at, \
                     last_at, occurrences, verified_fixed_at, snoozed_until, claim, \
                     came_back_after, ops, dismissed_at, notified) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                )?
                .execute(params![
                    r.key,
                    r.id,
                    r.code,
                    r.place,
                    r.state,
                    r.first_at_ms,
                    r.last_at_ms,
                    i64::try_from(r.occurrences).unwrap_or(i64::MAX),
                    r.verified_fixed_at_ms,
                    r.snoozed_until_ms,
                    r.claim,
                    r.came_back_after,
                    r.ops,
                    r.dismissed_at_ms,
                    r.notified
                ])?;
            }
            Row::Key(r) => {
                tx.prepare_cached(
                    "INSERT OR IGNORE INTO finding_keys (finding, op_key, last_at, runs) \
                     VALUES (?1, ?2, ?3, ?4)",
                )?
                .execute(params![
                    r.finding,
                    r.op_key,
                    r.last_at_ms,
                    r.runs.map(|n| i64::try_from(n).unwrap_or(i64::MAX))
                ])?;
            }
            Row::KeyRuns(r) => {
                let runs = i64::try_from(r.runs).unwrap_or(i64::MAX);
                match &r.op_key {
                    Some(key) => tx
                        .prepare_cached(
                            "UPDATE finding_keys SET runs = ?3 WHERE finding = ?1 AND op_key = ?2",
                        )?
                        .execute(params![r.finding, key, runs])?,
                    None => tx
                        .prepare_cached("UPDATE finding_keys SET runs = ?2 WHERE finding = ?1")?
                        .execute(params![r.finding, runs])?,
                };
            }
            Row::KeysCleared(finding) => {
                tx.prepare_cached("DELETE FROM finding_keys WHERE finding = ?1")?
                    .execute([finding])?;
            }
            Row::Occurrence(r) => {
                tx.prepare_cached(
                    "INSERT INTO occurrences (finding, at, seq, message, data, env_record, span, \
                     repeats, run) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                )?
                .execute(params![
                    r.finding,
                    r.at_ms,
                    i64::try_from(r.seq).unwrap_or(i64::MAX),
                    r.message,
                    r.data,
                    r.env_record,
                    r.span,
                    i64::try_from(r.repeats).unwrap_or(i64::MAX),
                    r.run
                ])?;
            }
            Row::Repeats(r) => {
                tx.prepare_cached(
                    "UPDATE occurrences SET repeats = ?4, data = COALESCE(?5, data) \
                     WHERE finding = ?1 AND at = ?2 AND seq = ?3",
                )?
                .execute(params![
                    r.finding,
                    r.at_ms,
                    i64::try_from(r.seq).unwrap_or(i64::MAX),
                    i64::try_from(r.repeats).unwrap_or(i64::MAX),
                    r.data
                ])?;
            }
            Row::Heartbeat(r) => {
                tx.prepare_cached(
                    "INSERT OR REPLACE INTO heartbeats (id, last_run, interval_s) \
                     VALUES (?1, ?2, ?3)",
                )?
                .execute(params![
                    r.id,
                    r.last_run_ms,
                    i64::try_from(r.interval_s).unwrap_or(i64::MAX)
                ])?;
            }
            Row::FixRun(r) => {
                tx.prepare_cached(
                    "INSERT OR REPLACE INTO fix_runs (id, finding, fix, at, result, undo) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )?
                .execute(params![r.id, r.finding, r.fix, r.at_ms, r.result, r.undo])?;
            }
            Row::EnvRecord(r) => {
                tx.prepare_cached(
                    "INSERT INTO env_records (hash, at, record) VALUES (?1, ?2, ?3) \
                     ON CONFLICT(hash) DO UPDATE SET at = MAX(at, excluded.at)",
                )?
                .execute(params![r.hash, r.at_ms, r.record])?;
            }
            Row::EnvFill(r) => {
                let mut fill = tx.prepare_cached(
                    "UPDATE occurrences SET env_record = ?1 \
                     WHERE span = ?2 AND at >= ?3 AND env_record IS NULL",
                )?;
                for span in &r.spans {
                    fill.execute(params![r.hash, span, r.since_ms])?;
                }
            }
            Row::Run(r) => {
                tx.prepare_cached(
                    "INSERT OR REPLACE INTO runs (id, kind, key, started, ended, env_hash, ok, \
                     findings) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                )?
                .execute(params![
                    r.id,
                    r.kind,
                    r.key,
                    r.started_ms,
                    r.ended_ms,
                    r.env_hash,
                    r.ok.map(i64::from),
                    r.findings
                ])?;
            }
        }
    }
    tx.commit()
}

/// The key `meta` keeps as `env_key` (64 hex digits). When it keeps none, a new random one is
/// written (`INSERT OR IGNORE`), and when it keeps a value that isn't a key (not 64 hex digits,
/// or not text), that value is replaced once (an `UPDATE` guarded on it); either way the key is
/// read back, so a kept key is never replaced. When `meta` can't be read, or the key can't be
/// read back, a key for this run only, and nothing is written.
fn env_key_of(conn: &Connection) -> [u8; 32] {
    use rusqlite::types::Value as Sql;
    let kept = || {
        conn.query_row("SELECT value FROM meta WHERE key = 'env_key'", [], |r| {
            r.get::<_, Sql>(0)
        })
        .optional()
    };
    let key_in = |value: &Sql| match value {
        Sql::Text(hex) => key_of_hex(hex),
        _ => None,
    };
    let old = match kept() {
        Err(_) => return new_env_key().0,
        Ok(Some(value)) => match key_in(&value) {
            Some(key) => return key,
            None => Some(value),
        },
        Ok(None) => None,
    };
    let (_, hex) = new_env_key();
    let _ = match &old {
        None => conn.execute(
            "INSERT OR IGNORE INTO meta (key, value) VALUES ('env_key', ?1)",
            [&hex],
        ),
        Some(old) => conn.execute(
            "UPDATE meta SET value = ?1 WHERE key = 'env_key' AND value IS ?2",
            params![hex, old],
        ),
    };
    match kept() {
        Ok(Some(value)) => key_in(&value).unwrap_or_else(|| new_env_key().0),
        _ => new_env_key().0,
    }
}

/// A new random key, with its 64 hex digits.
fn new_env_key() -> ([u8; 32], String) {
    let ids = lil_platform::RandomIds;
    let hex: String = (0..4)
        .map(|_| lil_platform::IdSource::id(&ids, "k")["k_".len()..].to_string())
        .collect();
    let key = key_of_hex(&hex).expect("four random ids make 64 hex digits");
    (key, hex)
}

/// 64 hex digits as 32 bytes.
fn key_of_hex(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 || !hex.is_ascii() {
        return None;
    }
    let mut key = [0u8; 32];
    for (i, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(key)
}

/// Prunes as of `now_ms` (module docs); by age only when `now_ms` is `known` to be right, or
/// the store has kept rows under this clock for a day.
fn prune(shared: &Shared, conn: &mut Connection, now_ms: i64, known: bool) -> rusqlite::Result<()> {
    let fixed = now_ms.saturating_sub(ms_of(PINNED_AFTER_FIX));
    // 1. Pinned evidence over its cap: the largest finding's middle first; then which events
    // are kept with it.
    let mut deleted = trim_pinned(conn, fixed)?;
    let events = keep_incidents(conn, fixed)?;
    shared.incident_events.store(events, Ordering::SeqCst);
    // 2. Older than 90 days.
    if known || clock_settled(conn, now_ms)? {
        deleted += prune_old(shared, conn, now_ms, fixed)?;
    }
    // 3. The oldest unpinned rows until the pages in use are under the cap.
    deleted += trim_to_cap(conn, fixed)?;
    if deleted > 0 {
        // The pragma frees one page per step: it runs to its end.
        let mut vacuum = conn.prepare("PRAGMA incremental_vacuum")?;
        let mut freeing = vacuum.query([])?;
        while freeing.next()?.is_some() {}
        drop(freeing);
        drop(vacuum);
        let _: Option<i64> = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))
            .optional()?;
    }
    Ok(())
}

/// Whether the store holds a row between [`CLOCK_SETTLED`] and [`CLOCK_KNOWN`] old as of
/// `now_ms` (module docs, "A wrong wall clock").
fn clock_settled(conn: &Connection, now_ms: i64) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM errors WHERE at BETWEEN ?1 AND ?2) \
         OR EXISTS (SELECT 1 FROM events WHERE at BETWEEN ?1 AND ?2) \
         OR EXISTS (SELECT 1 FROM occurrences WHERE at BETWEEN ?1 AND ?2) \
         OR EXISTS (SELECT 1 FROM runs WHERE started BETWEEN ?1 AND ?2)",
        [
            now_ms.saturating_sub(ms_of(CLOCK_KNOWN)),
            now_ms.saturating_sub(ms_of(CLOCK_SETTLED)),
        ],
        |r| r.get(0),
    )
}

/// The rows older than 90 days as of `now_ms` go (module docs).
fn prune_old(
    shared: &Shared,
    conn: &Connection,
    now_ms: i64,
    fixed: i64,
) -> rusqlite::Result<usize> {
    let old = now_ms.saturating_sub(ms_of(KEEP_FOR));
    // A row written after one that is still young is young, whatever its time says.
    let in_turn = |table: &str| {
        format!(
            "at < ?1 AND id < COALESCE((SELECT MIN(id) FROM {table} \
             WHERE at BETWEEN ?1 AND {now_ms}), {})",
            i64::MAX
        )
    };
    let mut deleted = 0;
    for (table, loose) in [("errors", "1"), ("events", LOOSE_EVENT)] {
        deleted += conn.execute(
            &format!("DELETE FROM {table} WHERE {} AND {loose}", in_turn(table)),
            [old],
        )?;
    }
    deleted += conn.execute(
        &format!(
            "DELETE FROM occurrences WHERE {} AND finding NOT IN ({})",
            in_turn("occurrences"),
            pinned(2)
        ),
        params![old, fixed],
    )?;
    // The closed findings with nothing left, and all that is theirs.
    let gone: Vec<String> = conn
        .prepare(
            "SELECT key FROM findings WHERE last_at < ?1 \
             AND ((state = 'verified_fixed' AND COALESCE(verified_fixed_at, last_at) < ?1) \
             OR (state = 'dismissed' AND COALESCE(dismissed_at, last_at) < ?1)) \
             AND key NOT IN (SELECT finding FROM occurrences)",
        )?
        .query_map([old], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for key in &gone {
        conn.execute("DELETE FROM finding_keys WHERE finding = ?1", [key])?;
        let runs = conn
            .prepare("SELECT id, result, undo FROM fix_runs WHERE finding = ?1 ORDER BY at, id")?
            .query_map([key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<Vec<(String, String, Option<String>)>>>()?;
        let kept = undone_put_backs(runs.iter().map(|(id, result, undo)| {
            let undo = undo.as_deref().and_then(|u| serde_json::from_str(u).ok());
            (id.as_str(), result == "undone", undo)
        }));
        for (id, ..) in runs.iter().filter(|(id, ..)| !kept.contains(id)) {
            conn.execute("DELETE FROM fix_runs WHERE id = ?1", [id])?;
        }
        deleted += conn.execute("DELETE FROM findings WHERE key = ?1", [key])?;
    }
    shared
        .forgotten
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .extend(gone);
    // A run a kept occurrence happened in, or that a pinned finding's "what changed" compares
    // against, is kept, and so is its record (below).
    deleted += conn.execute(
        &format!(
            "DELETE FROM runs WHERE started < ?1 \
             AND id NOT IN (SELECT run FROM occurrences WHERE run IS NOT NULL) \
             AND id NOT IN (SELECT base FROM (SELECT {} AS base FROM findings pinned_finding \
             WHERE pinned_finding.key IN ({})) WHERE base IS NOT NULL)",
            base_run("pinned_finding.key", "pinned_finding.id"),
            pinned(2)
        ),
        params![old, fixed],
    )?;
    deleted += conn.execute(
        "DELETE FROM env_records WHERE at < ?1 \
         AND hash NOT IN (SELECT env_record FROM occurrences WHERE env_record IS NOT NULL) \
         AND hash NOT IN (SELECT env_hash FROM runs WHERE env_hash IS NOT NULL)",
        [old],
    )?;
    Ok(deleted)
}

/// The fix runs that outlive their closed finding. Recovery puts no orphan back whose last
/// put-back you undid (Appendix M "Orphans"), and only the fix runs say so. Of one finding's
/// `runs`, oldest first, each its id, whether it was undone and what its undo records: the
/// undone ones that are the last put-back of an orphan (the same path and files), and the last
/// put-back of every other orphan those name.
pub(super) fn undone_put_backs<'a>(
    runs: impl Iterator<Item = (&'a str, bool, Option<serde_json::Value>)>,
) -> HashSet<String> {
    let mut last = HashMap::new();
    let mut undone = Vec::new();
    for (id, was_undone, undo) in runs {
        let list = undo.and_then(|mut u| u.get_mut("put_back").map(serde_json::Value::take));
        let list: Vec<PutBack> = list
            .and_then(|l| serde_json::from_value(l).ok())
            .unwrap_or_default();
        let orphans: Vec<_> = list
            .into_iter()
            .map(|p| {
                let mut files: Vec<_> = (p.moved.into_iter())
                    .map(|m| (path_key(&m.from), m.sha256))
                    .collect();
                files.sort();
                (path_key(&p.orphan), files)
            })
            .collect();
        for orphan in &orphans {
            last.insert(orphan.clone(), id);
        }
        if was_undone {
            undone.push((id, orphans));
        }
    }
    undone
        .iter()
        .filter(|(id, orphans)| orphans.iter().any(|o| last[o] == *id))
        .flat_map(|(_, orphans)| orphans.iter().map(|o| last[o].to_string()))
        .collect()
}

/// The bytes of the pinned occurrences ([`OCCURRENCE_BYTES`]).
fn pinned_occurrence_bytes(conn: &Connection, fixed: i64) -> rusqlite::Result<i64> {
    let sql = format!(
        "SELECT COALESCE(SUM({OCCURRENCE_BYTES}), 0) FROM occurrences WHERE finding IN ({})",
        pinned(1)
    );
    conn.query_row(&sql, [fixed], |r| r.get(0))
}

/// The times of the pinned occurrences, ascending.
fn pinned_times(conn: &Connection, fixed: i64) -> rusqlite::Result<Vec<i64>> {
    conn.prepare(&format!(
        "SELECT DISTINCT at FROM occurrences WHERE finding IN ({}) ORDER BY at",
        pinned(1)
    ))?
    .query_map([fixed], |r| r.get(0))?
    .collect()
}

/// [`INCIDENT_MARGIN`] around each of `times` (Unix ms, ascending), no window touching another.
pub(super) fn windows(times: &[i64]) -> Vec<(i64, i64)> {
    let margin = ms_of(INCIDENT_MARGIN);
    let mut windows: Vec<(i64, i64)> = Vec::new();
    for at in times {
        let (from, to) = (at.saturating_sub(margin), at.saturating_add(margin));
        match windows.last_mut() {
            Some(last) if from <= last.1 => last.1 = to,
            _ => windows.push((from, to)),
        }
    }
    windows
}

/// Lists in `temp.incident` the times whose events are kept with the pinned occurrences (module
/// docs): [`INCIDENT_MARGIN`] around each, no window touching another, as far back as what the
/// occurrences leave of [`PINNED_CAP`] holds their events; those events' bytes.
fn keep_incidents(conn: &Connection, fixed: i64) -> rusqlite::Result<u64> {
    conn.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS incident (from_at INTEGER PRIMARY KEY, to_at INTEGER); \
         DELETE FROM temp.incident;",
    )?;
    let mut add = conn.prepare("INSERT INTO temp.incident VALUES (?1, ?2)")?;
    for window in windows(&pinned_times(conn, fixed)?) {
        add.execute(window)?;
    }
    let cap = i64::try_from(PINNED_CAP).unwrap_or(i64::MAX);
    let room = cap.saturating_sub(pinned_occurrence_bytes(conn, fixed)?);
    let mut events = conn.prepare(&format!(
        "SELECT at, {EVENT_BYTES} FROM temp.incident JOIN events ON at BETWEEN from_at AND to_at \
         ORDER BY at DESC"
    ))?;
    let mut rows = events.query([])?;
    let mut bytes = 0;
    while let Some(row) = rows.next()? {
        let (at, size): (i64, i64) = (row.get(0)?, row.get(1)?);
        if bytes + size > room {
            conn.execute("DELETE FROM temp.incident WHERE to_at <= ?1", [at])?;
            conn.execute(
                "UPDATE temp.incident SET from_at = ?1 + 1 WHERE from_at <= ?1",
                [at],
            )?;
            break;
        }
        bytes += size;
    }
    Ok(u64::try_from(bytes).unwrap_or(0))
}

fn trim_pinned(conn: &Connection, fixed: i64) -> rusqlite::Result<usize> {
    let mut deleted = 0;
    let keep = i64::from(KEEP_FIRST + KEEP_LAST);
    let cap = i64::try_from(PINNED_CAP).unwrap_or(i64::MAX);
    loop {
        let pinned_bytes = pinned_occurrence_bytes(conn, fixed)?;
        if pinned_bytes <= cap {
            return Ok(deleted);
        }
        let largest: Option<(String, i64)> = conn
            .query_row(
                &format!(
                    "SELECT finding, COUNT(*) FROM occurrences WHERE finding IN ({}) \
                     GROUP BY finding HAVING COUNT(*) > ?2 \
                     ORDER BY SUM({OCCURRENCE_BYTES}) DESC LIMIT 1",
                    pinned(1)
                ),
                params![fixed, keep],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((finding, count)) = largest else {
            // Every pinned finding is down to its first and last occurrences.
            return Ok(deleted);
        };
        // Its middle, oldest first, as far as brings the evidence under the cap.
        let middle: Vec<(i64, i64)> = conn
            .prepare(&format!(
                "SELECT id, {OCCURRENCE_BYTES} FROM occurrences WHERE finding = ?1 \
                 ORDER BY at, seq, id LIMIT ?2 OFFSET ?3"
            ))?
            .query_map(params![finding, count - keep, i64::from(KEEP_FIRST)], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut excess = pinned_bytes - cap;
        let mut delete = conn.prepare_cached("DELETE FROM occurrences WHERE id = ?1")?;
        for (id, bytes) in middle {
            if excess <= 0 {
                break;
            }
            deleted += delete.execute([id])?;
            excess -= bytes;
        }
    }
}

fn trim_to_cap(conn: &Connection, fixed: i64) -> rusqlite::Result<usize> {
    let cap = i64::try_from(STORE_CAP).unwrap_or(i64::MAX);
    let mut deleted = 0;
    loop {
        let used = used_bytes(conn)?;
        if used < cap {
            return Ok(deleted);
        }
        let rows: i64 = conn.query_row(
            "SELECT (SELECT COUNT(*) FROM errors) + (SELECT COUNT(*) FROM events) \
             + (SELECT COUNT(*) FROM occurrences)",
            [],
            |r| r.get(0),
        )?;
        if rows == 0 {
            return Ok(deleted);
        }
        // Enough of the oldest rows, at the average row's size, to come under the cap, and a
        // tenth more; the loop measures again.
        let average = (used / rows).max(1);
        let n = ((used - cap) / average + 1) * 11 / 10 + 16;
        // A row is as new as the newest row its table held when it was written, so the rows go in
        // the order they were written, across the tables too: from each, those up to an id.
        let upto: Vec<(i64, i64)> = conn
            .prepare(&format!(
                "WITH rows AS (SELECT 0 AS t, id, at FROM errors \
                     UNION ALL SELECT 1, id, at FROM events WHERE {LOOSE_EVENT} \
                     UNION ALL SELECT 2, id, at FROM occurrences WHERE finding NOT IN ({})), \
                 aged AS (SELECT t, id, \
                     MAX(at) OVER (PARTITION BY t ORDER BY id) AS newest FROM rows) \
                 SELECT t, MAX(id) FROM (SELECT t, id FROM aged ORDER BY newest, id LIMIT ?2) \
                 GROUP BY t",
                pinned(1)
            ))?
            .query_map(params![fixed, n], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut gone = 0;
        for (table, id) in upto {
            gone += match table {
                0 => conn.execute("DELETE FROM errors WHERE id <= ?1", [id])?,
                1 => conn.execute(
                    &format!("DELETE FROM events WHERE id <= ?1 AND {LOOSE_EVENT}"),
                    [id],
                )?,
                _ => conn.execute(
                    &format!(
                        "DELETE FROM occurrences WHERE id <= ?1 AND finding NOT IN ({})",
                        pinned(2)
                    ),
                    params![id, fixed],
                )?,
            };
        }
        if gone == 0 {
            // Only pinned rows are left.
            return Ok(deleted);
        }
        deleted += gone;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A core that dies as it makes a new store file leaves one without tables, which the next
    /// start makes anew, or one that says when it replaced an earlier file: both come in one
    /// commit, so a file with its version set always has the moment.
    #[test] // spec: QA-105
    fn a_new_files_tables_come_with_the_moment_it_replaced_another() {
        let mut conn = Connection::open_in_memory().unwrap();
        assert!(migrate(&mut conn, 0, Some(1_234)).is_ok());
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, USER_VERSION);
        let kept: Option<String> = conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'replaced_at'",
                [],
                |r| r.get(0),
            )
            .optional()
            .unwrap();
        assert_eq!(kept.as_deref(), Some("1234"));
    }

    /// QA-110: the install's key is kept once and never replaced: a store with none keeps a
    /// new one and gives it again; a kept key is given as kept; a value that isn't a key (not
    /// text, or not 64 hex digits) is replaced once, and the new key stays across later opens.
    #[test] // spec: QA-110
    fn the_env_key_is_kept_once_and_never_replaced() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);")
            .unwrap();
        let made = env_key_of(&conn);
        assert_eq!(env_key_of(&conn), made);
        let (kept, hex) = new_env_key();
        conn.execute("UPDATE meta SET value = ?1 WHERE key = 'env_key'", [&hex])
            .unwrap();
        assert_eq!(env_key_of(&conn), kept, "the kept key");
        for corrupt in ["X'00ff'", "'not a key'"] {
            conn.execute(
                &format!("UPDATE meta SET value = {corrupt} WHERE key = 'env_key'"),
                [],
            )
            .unwrap();
            let replaced = env_key_of(&conn);
            assert_ne!(replaced, kept, "{corrupt}");
            assert_eq!(env_key_of(&conn), replaced, "{corrupt}: kept");
            assert_eq!(env_key_of(&conn), replaced, "{corrupt}: kept again");
        }
    }

    /// QA-110: a `meta` that can't be read gives a key for each run only, and nothing is
    /// written.
    #[test] // spec: QA-110
    fn an_unreadable_env_key_is_this_runs_only() {
        let conn = Connection::open_in_memory().unwrap();
        let first = env_key_of(&conn);
        assert_ne!(env_key_of(&conn), first, "a key for that run only");
        let tables: i64 = conn
            .query_row("SELECT COUNT(*) FROM sqlite_master", [], |r| r.get(0))
            .unwrap();
        assert_eq!(tables, 0, "nothing written");
    }

    #[test] // spec: QA-105, QA-117
    fn the_sink_takes_no_more_than_its_bound() {
        let shared = Arc::new(Shared {
            conn: Mutex::new(None),
            reader: Mutex::new(None),
            lines: Mutex::new(Vec::new()),
            file: None,
            writer_gone: AtomicBool::new(false),
            memory_only: AtomicBool::new(false),
            failed_writes: AtomicU64::new(0),
            incident_events: AtomicU64::new(0),
            incident_logs: AtomicU64::new(0),
            unavailable: Mutex::new(Unavailable::default()),
            scrub: Mutex::new(None),
            forgotten: Mutex::new(Vec::new()),
        });
        let (tx, _rx) = mpsc::channel();
        let sink = StoreSink {
            shared: shared.clone(),
            tx,
            clock: Arc::new(lil_platform::SystemClock::new()),
        };
        let (topic, line): (Arc<str>, Arc<str>) = (Arc::from("t"), Arc::from("{}"));
        for seq in 0..MAX_QUEUED_EVENTS {
            assert!(sink.published(&topic, seq as u64, None, false, &line));
        }
        assert!(
            !sink.published(&topic, 0, None, false, &line),
            "one past the bound"
        );
        assert_eq!(shared.lines().len(), MAX_QUEUED_EVENTS);
        // A leave-out isn't queued, and isn't a drop.
        let telemetry: Arc<str> = Arc::from("telemetry");
        assert!(sink.published(&telemetry, 1, Some("sample"), true, &line));
        assert_eq!(shared.lines().len(), MAX_QUEUED_EVENTS);
        // A stopped writer takes nothing, even with room.
        shared.lines().clear();
        shared.writer_gone.store(true, Ordering::SeqCst);
        assert!(!sink.published(&topic, 0, None, false, &line));
    }

    /// Neither read of the event log sorts: the newest-first read walks the rowid, the read
    /// of one topic walks `events_topic` (`topics` takes one such read per topic).
    #[test] // spec: APP-134, QA-106
    fn the_event_log_reads_walk_an_index_and_never_sort() {
        let conn = memory().unwrap();
        for (sql, index) in [
            (EVENTS_NEWEST, "INTEGER PRIMARY KEY"),
            (EVENTS_NEWEST_OF_TOPIC, "events_topic"),
        ] {
            let args = if sql == EVENTS_NEWEST { 1 } else { 2 };
            let plan: Vec<String> = conn
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                .unwrap()
                .query_map(rusqlite::params_from_iter((0..args).map(|_| 1_i64)), |r| {
                    r.get::<_, String>(3)
                })
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            let plan = plan.join("; ");
            assert!(plan.contains(index), "{sql}: {plan}");
            assert!(!plan.contains("TEMP B-TREE"), "{sql}: {plan}");
        }
    }

    /// Known issues read each distinct record hash of a finding once, the one last used first.
    #[test] // spec: QA-119
    fn a_findings_record_hashes_are_distinct_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(
            &dir.path().join(STORE_FILE),
            Arc::new(lil_platform::SystemClock::new()),
        );
        // Recent times, so no prune by age takes the rows.
        let now = ms(SystemTime::now());
        let row = |finding: &str, at_ms: i64, seq: u64, env: Option<&str>| {
            Row::Occurrence(OccurrenceRow {
                finding: finding.into(),
                at_ms: now - 10_000 + at_ms,
                seq,
                message: "m".into(),
                data: None,
                env_record: env.map(String::from),
                span: None,
                repeats: 1,
                run: None,
            })
        };
        store.write(vec![
            row("k", 1_000, 1, Some("a")),
            row("k", 2_000, 2, Some("b")),
            row("k", 3_000, 3, None),
            row("k", 4_000, 4, Some("a")),
            row("k", 4_000, 5, Some("c")),
            row("other", 9_000, 1, Some("d")),
        ]);
        store.flush();
        assert_eq!(store.env_record_hashes("k"), ["c", "a", "b"]);
        assert!(store.env_record_hashes("none").is_empty());
        store.close();
    }

    #[test] // spec: QA-105
    fn the_copy_is_named_after_the_old_version() {
        let copy = migration_copy(&Path::new("x").join("diagnostics.db"), 0);
        assert_eq!(copy, Path::new("x").join("diagnostics.db.v0"));
    }
}
