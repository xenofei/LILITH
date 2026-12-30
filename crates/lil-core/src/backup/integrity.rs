//! The idle-time integrity pass (OPS-109; Appendix L "The integrity pass"): it re-hashes the
//! files of every sealed version against their manifests and runs `PRAGMA integrity_check` on the
//! state databases, in small resumable steps, and reports what doesn't match. It reads; it never
//! changes, moves or repairs anything.
//!
//! **Scopes and cycles.** Each open workspace is a scope (its id): a cycle of it checks its
//! sealed files, manifest by manifest in path order and each manifest's files in path order, then
//! its `state.db`. The suite's own `state.db` is the scope [`SUITE_SCOPE`], with a cycle of its
//! own. What a scope's cycle has done ([`Cycle`]: the cursor, the databases done, the counts),
//! the file a step stopped in partway and the findings are kept in the suite `state.db` (suite
//! migrations 18 and 19), so a restart continues where it stopped.
//!
//! **A step** ([`Pass::step`]) checks from the cursor until it has read [`Timing::step_bytes`] or
//! looked at [`Timing::step_files`] files, then saves the cursor, the findings and the counts in
//! one transaction. It stops partway through a file when its bytes run out, and keeps that
//! file's hash state ([`Partial`]: the SHA-256 state, the offset, and what tells an empty, all-zero
//! or LFS-pointer file) with the cursor: the next step goes on from that offset when the file is
//! still the same one (its file id, size and last write), and reads it from the start when it
//! changed. A database is checked whole by `integrity_check`: it waits for a step of its own when it
//! doesn't fit what is left of one. Its reads run on a blocking thread, through the core's
//! [`Probe`], and a database is checked through a read-only connection of its own, so no call
//! ever waits for a step. `stop` is asked before each file and each block of [`BLOCK`] bytes, and
//! while a database is checked: once it says so the step ends, keeping the file it was reading
//! partway.
//!
//! **What a check finds** ([`Kind`]): a sealed file that isn't there is `missing`; one whose
//! SHA-256 (an LFS pointer's `oid`) isn't its manifest's is `damaged` when it is empty or all
//! zeros (the part of CORE-034's mark the file itself tells) and `changed` otherwise; a database
//! whose `integrity_check` fails, or that can't be read as a database, is `database`. A file that is
//! online-only in a synced folder (a cloud placeholder, [`FileIdentity::is_cloud_placeholder`])
//! is never opened, so never downloaded: it is counted as skipped, and its finding, if it has
//! one, stays; an online-only manifest is counted apart (`skipped_manifests`), and its files'
//! findings stay. A file, manifest or database that can't be read now (locked, denied, not
//! parsed) is no finding either way: a finding it has stays. A file is `missing` only while its
//! manifest is still there: when the drive or the asset's folder went away after the manifest was
//! read, neither is found, and the file counts as one that can't be read now.
//!
//! **A second look.** A manifest that can't be read can be one that is just being replaced, so its
//! files aren't left for the next cycle: once the cycle has checked everything else, it goes through
//! such manifests once more ([`Again`]), without waiting for any. One that still can't be read is
//! left, so the cycle always ends.
//!
//! **Findings** are raised once: a later cycle that finds one again keeps it as it is (its
//! `found_at` too), a check that finds the file or database matching again drops it, and a
//! cycle's end drops the ones it didn't find again (their version is gone). [`Pass::step`]
//! returns the new ones, for the caller's one `integrity_mismatch` event each; and every
//! mismatch it saw, known or new ([`Mismatch`]), and whether its cycle ended with no finding left
//! (`clean`), for Diagnostics, which hears of what is still wrong in every cycle.
//!
//! **When steps run** is the caller's: [`Activity`] tells how long the core has been idle for
//! the pass (no job, backup or counted call), and whether a call has started since a step began.
//!
//! No path is ever in a log line here: paths go only into the findings, which the tools give to
//! `ui:*` and `cli` callers alone (Appendix L "Paths").

use std::collections::{HashMap, HashSet};
use std::io::{self, Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use lil_platform::Clock;
use lil_platform::fs::{FileIdentity, Probe};
use lil_schema::hex;
use rusqlite::{OptionalExtension as _, params};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::digest::common::hazmat::{SerializableState as _, SerializedState};
use sha2::{Digest as _, Sha256};

use super::records::sql;
use super::restore::{asset_folder, joined};
use super::stage::relative;
use crate::state::{StateDb, StateError};
use crate::store::FailPoints;

/// The scope of the suite's own `state.db`.
pub const SUITE_SCOPE: &str = "suite";

/// The most a step reads before it saves its cursor (OPS-109).
pub const STEP_BYTES: u64 = 256 * 1024 * 1024;

/// The most files a step looks at, so its one transaction stays small.
pub const STEP_FILES: u64 = 1000;

/// How much of a file is read between two looks at `stop`.
pub const BLOCK: usize = 1024 * 1024;

/// How long nothing may have held the pass off before a step runs (OPS-109).
pub const IDLE_AFTER: Duration = Duration::from_secs(5 * 60);

/// How long after a cycle ended the next one starts (OPS-109).
pub const CYCLE_EVERY: Duration = Duration::from_secs(30 * 24 * 3600);

/// How long a database may go without a whole check before Diagnostics says so.
pub const DB_OVERDUE: Duration = Duration::from_secs(14 * 24 * 3600);

/// How often the core looks whether a step may run.
pub const POLL: Duration = Duration::from_secs(1);

/// The most findings `integrity.status` lists (Appendix L `ITEMS_LISTED`).
pub const FINDINGS_LISTED: usize = super::records::ITEMS_LISTED;

/// A finding's path for the suite's `state.db`.
pub const SUITE_DB_PATH: &str = "<local>/state.db";

/// A finding's path for a workspace's `state.db`.
pub const WORKSPACE_DB_PATH: &str = "<workspace-local>/state.db";

/// The longest the fail point `integrity.mid_hash` holds a step.
const HOLD_AT_MOST: Duration = Duration::from_secs(60);

/// The pass's times and sizes (OPS-109): [`Timing::default`] in the core; in-process tests make
/// them small.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    /// How long the core must have been idle for the pass before a step runs.
    pub idle_after: Duration,
    /// The most a step reads.
    pub step_bytes: u64,
    /// The most files a step looks at.
    pub step_files: u64,
    /// How long after a cycle ended the next one starts.
    pub cycle_every: Duration,
    /// How often the core looks whether a step may run.
    pub poll: Duration,
    /// How long a database may go without a whole check before it is overdue.
    pub db_overdue: Duration,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing {
            idle_after: IDLE_AFTER,
            step_bytes: STEP_BYTES,
            step_files: STEP_FILES,
            cycle_every: CYCLE_EVERY,
            poll: POLL,
            db_overdue: DB_OVERDUE,
        }
    }
}

/// What a finding is (Appendix L "A finding").
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Missing,
    Changed,
    Damaged,
    Database,
}

impl Kind {
    /// `missing`, `changed`, `damaged` or `database`.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Missing => "missing",
            Kind::Changed => "changed",
            Kind::Damaged => "damaged",
            Kind::Database => "database",
        }
    }

    fn parse(s: &str) -> Kind {
        match s {
            "missing" => Kind::Missing,
            "damaged" => Kind::Damaged,
            "database" => Kind::Database,
            _ => Kind::Changed,
        }
    }
}

/// One finding, as `integrity.status` gives it (Appendix L "A finding"): `path` only for `ui:*`
/// and `cli` callers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Finding {
    /// The sealed version's ref, `null` for a database.
    pub r#ref: Option<String>,
    /// The workspace-relative path, or [`WORKSPACE_DB_PATH`] or [`SUITE_DB_PATH`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub kind: Kind,
    /// When it was first found, RFC 3339 in UTC.
    pub found_at: String,
}

/// What `integrity.status` answers (Appendix L).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Status {
    /// When the scope's last cycle ended, RFC 3339 in UTC.
    pub last_full: Option<String>,
    /// The share of the cycle under way done; 100 between cycles.
    pub cursor_percent: u8,
    /// The online-only files skipped: by the last cycle that ended, or by the one under way
    /// while none has ended.
    pub skipped: u64,
    /// The online-only manifests skipped, whose files weren't checked, counted apart from
    /// `skipped` and by the same rule.
    pub skipped_manifests: u64,
    /// At most [`FINDINGS_LISTED`], oldest first.
    pub findings: Vec<Finding>,
    /// Every finding of the scopes.
    pub findings_total: u64,
    /// The scopes' databases, each with when it was last checked whole.
    pub databases: Vec<DatabaseCheck>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub findings_cut: Option<bool>,
}

/// A database of `integrity.status` (Appendix L): named by its role, never by a path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DatabaseCheck {
    /// `suite state` or `workspace state`.
    pub role: String,
    /// When its `integrity_check` last ran to its end, RFC 3339 in UTC; `null` before the first.
    pub last_checked: Option<String>,
    /// It hasn't been checked whole for more than [`Timing::db_overdue`] (since the pass first
    /// knew it, when it never was).
    pub overdue: bool,
}

/// A scope's cycle, as the suite `state.db` keeps it (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cycle {
    /// How many cycles the scope has started (0: none yet).
    pub cycle: i64,
    /// A cycle is under way.
    pub running: bool,
    /// The last file checked: its manifest's workspace-relative path and its path in the asset
    /// folder; an empty path for a manifest whose files weren't listed (online-only, unreadable).
    pub cursor: Option<(String, String)>,
    /// The databases of the cycle checked so far.
    pub databases_done: u32,
    /// The online-only files the cycle under way skipped.
    pub skipped: u64,
    /// Those the last cycle that ended skipped.
    pub last_skipped: u64,
    /// The online-only manifests the cycle under way skipped.
    pub skipped_manifests: u64,
    /// Those the last cycle that ended skipped.
    pub last_skipped_manifests: u64,
    pub percent: u8,
    /// When the last cycle ended, Unix seconds.
    pub last_full: Option<i64>,
}

impl Cycle {
    /// The cycle that starts after this one: under way, from the start, with the last ended
    /// cycle's counts kept.
    fn next(&self) -> Cycle {
        Cycle {
            cycle: self.cycle + 1,
            running: true,
            cursor: None,
            databases_done: 0,
            skipped: 0,
            last_skipped: self.last_skipped,
            skipped_manifests: 0,
            last_skipped_manifests: self.last_skipped_manifests,
            percent: 0,
            last_full: self.last_full,
        }
    }
}

/// What a scope's step checks (module docs).
#[derive(Debug, Clone)]
pub struct Target {
    /// A workspace id, or [`SUITE_SCOPE`].
    pub scope: String,
    /// The workspace's sealed files, for a workspace.
    pub files: Option<Files>,
    /// The databases, checked after the files.
    pub databases: Vec<Database>,
}

/// A workspace's sealed files: its folder, its id (for the refs) and its manifests.
#[derive(Debug, Clone)]
pub struct Files {
    pub root: PathBuf,
    pub workspace_id: String,
    /// Workspace-relative, `/`-separated; in any order (a step sorts them).
    pub manifests: Vec<String>,
}

/// One database a cycle checks.
#[derive(Debug, Clone)]
pub struct Database {
    /// Its finding's path ([`WORKSPACE_DB_PATH`] or [`SUITE_DB_PATH`]).
    pub path: String,
    pub file: PathBuf,
}

/// How a step begins (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// Go on with the cycle under way, and start none.
    Continue,
    /// Go on with the cycle under way, or start one when none ran yet or the last ended `every`
    /// ago or more (the idle pass).
    IfDue { every: Duration },
    /// Go on with the cycle under way, or start one (`integrity.run`; with `full: true` it
    /// starts one first, with [`Pass::restart`]).
    Begin,
}

/// A sealed file or a database that a step saw not matching its record, known before or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mismatch {
    pub kind: Kind,
    /// The sealed version's ref, `None` for a database.
    pub r#ref: Option<String>,
    /// Its finding's path.
    pub path: String,
}

/// What one step did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// No cycle was under way or due: the step did nothing.
    pub idle: bool,
    /// The files whose check ended in this step (found, matched, missing, or mismatched).
    pub checked_files: u64,
    pub checked_bytes: u64,
    /// The new findings, for one event each.
    pub found: Vec<Kind>,
    /// Every mismatch it saw, the known ones too.
    pub mismatched: Vec<Mismatch>,
    /// The cycle ended in this step and left the scope no finding, a kept one included.
    pub clean: bool,
    /// The online-only files it skipped.
    pub skipped: u64,
    /// The online-only manifests it skipped.
    pub skipped_manifests: u64,
    /// The cycle ended in this step.
    pub cycle_done: bool,
    /// `stop` ended it before its budget or its cycle did.
    pub stopped: bool,
}

/// The file a step stopped in partway (module docs): which file, as it was, and its hash so far.
#[derive(Clone)]
pub struct Partial {
    /// Its finding's path (workspace-relative).
    path: String,
    file_id: Option<[u8; 16]>,
    size: u64,
    last_write: i64,
    change_time: Option<i64>,
    /// The bytes hashed so far.
    offset: u64,
    hasher: Sha256,
    /// Every byte so far is zero.
    zeros: bool,
    /// Its first bytes, up to an LFS pointer's longest.
    head: Vec<u8>,
}

impl std::fmt::Debug for Partial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Partial")
            .field("offset", &self.offset)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl Partial {
    /// Whether `id` is still the file this was read from.
    fn same_file(&self, id: &FileIdentity) -> bool {
        self.file_id == id.file_id
            && self.size == id.size
            && self.last_write == id.last_write
            && self.change_time == id.change_time
    }

    /// The `hash_state` blob: [`STATE_TAG`], the change time (a byte saying whether there is
    /// one, then 8 bytes little-endian) and the SHA-256 state.
    fn state_blob(&self) -> Vec<u8> {
        let mut blob = STATE_TAG.to_vec();
        blob.push(u8::from(self.change_time.is_some()));
        blob.extend_from_slice(&self.change_time.unwrap_or(0).to_le_bytes());
        blob.extend_from_slice(self.hasher.serialize().as_slice());
        blob
    }

    /// The change time and the SHA-256 state of a `hash_state` blob; none when its tag isn't
    /// [`STATE_TAG`] (another format, or another sha2) or it doesn't read.
    fn from_blob(blob: &[u8]) -> Option<(Option<i64>, Sha256)> {
        let rest = blob.strip_prefix(STATE_TAG)?;
        let (&has, rest) = rest.split_first()?;
        let (time, state) = rest.split_at_checked(8)?;
        let time = i64::from_le_bytes(time.try_into().ok()?);
        let state = SerializedState::<Sha256>::try_from(state).ok()?;
        Some((
            (has != 0).then_some(time),
            Sha256::deserialize(&state).ok()?,
        ))
    }
}

/// The format tag of a saved hash state: this format, and the sha2 whose state it holds (a test
/// checks it against `Cargo.lock`). A state saved under another tag is dropped, and its file is
/// read from its start.
const STATE_TAG: &[u8] = b"lil-integrity-v1 sha2-0.11.1:";

/// What a step's walk learned about one path.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Seen {
    /// It matches: a finding of it goes.
    Matches,
    /// It doesn't: a finding of it is made, or kept.
    Mismatch(Kind),
    /// It wasn't read (online-only, or unreadable now): a finding of it stays.
    Kept,
}

/// One path the walk looked at, by its finding's path.
#[derive(Debug, Clone)]
struct Look {
    path: String,
    r#ref: Option<String>,
    seen: Seen,
}

/// The manifests a cycle couldn't read and looks at once more at its end (module docs). Kept in
/// memory only: after a restart of the core they wait for the next cycle.
#[derive(Debug, Clone, Default)]
struct Again {
    /// The cycle they are of ([`Cycle::cycle`]).
    cycle: i64,
    /// In path order.
    manifests: Vec<String>,
    /// Everything else is checked: the cursor is among these now.
    begun: bool,
}

/// What a step's walk did, for its one transaction.
#[derive(Debug, Default)]
struct Walked {
    looks: Vec<Look>,
    /// Folders whose findings stay: an online-only or unreadable manifest's asset folder.
    kept_under: Vec<String>,
    cursor: Option<(String, String)>,
    /// The file the step stopped in partway, if it did.
    partial: Option<Partial>,
    again: Again,
    databases_done: u32,
    /// The files whose check ended.
    files: u64,
    /// The files and the unlisted manifests looked at, for [`Timing::step_files`].
    visited: u64,
    bytes: u64,
    skipped: u64,
    skipped_manifests: u64,
    stopped: bool,
    /// Every file and database of the cycle is checked.
    done: bool,
    percent: u8,
}

/// The integrity pass's steps over the suite `state.db` (module docs).
#[derive(Clone)]
pub struct Pass {
    db: Arc<StateDb>,
    probe: Arc<dyn Probe>,
    fp: Arc<FailPoints>,
    clock: Arc<dyn Clock>,
    /// By scope.
    again: Arc<Mutex<HashMap<String, Again>>>,
}

impl std::fmt::Debug for Pass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pass").finish_non_exhaustive()
    }
}

/// Asked during a step: `true` ends it (module docs).
pub type Stop = Arc<dyn Fn() -> bool + Send + Sync>;

impl Pass {
    /// A pass whose state is in the suite database `db`, reading files through `probe`.
    pub fn new(
        db: Arc<StateDb>,
        probe: Arc<dyn Probe>,
        fp: Arc<FailPoints>,
        clock: Arc<dyn Clock>,
    ) -> Pass {
        Pass {
            db,
            probe,
            fp,
            clock,
            again: Arc::default(),
        }
    }

    fn now_secs(&self) -> i64 {
        self.clock
            .utc_now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
    }

    /// The cycle of `scope` as it is kept (the default before its first).
    ///
    /// # Errors
    /// The database's errors.
    pub async fn cycle(&self, scope: &str) -> Result<Cycle, StateError> {
        let scope = scope.to_string();
        self.db.call(move |conn| read_cycle(conn, &scope)).await
    }

    /// Whether a step of `scope` would do anything now with `start`.
    ///
    /// # Errors
    /// The database's errors.
    pub async fn due(&self, scope: &str, start: Start) -> Result<bool, StateError> {
        let cycle = self.cycle(scope).await?;
        Ok(cycle.running || self.starts(&cycle, start))
    }

    /// Whether `start` begins a new cycle of a scope whose cycle is `cycle`.
    fn starts(&self, cycle: &Cycle, start: Start) -> bool {
        match start {
            Start::Continue => false,
            Start::Begin => !cycle.running,
            Start::IfDue { every } => {
                !cycle.running
                    && cycle.last_full.is_none_or(|ended| {
                        let every = i64::try_from(every.as_secs()).unwrap_or(i64::MAX);
                        self.now_secs().saturating_sub(ended) >= every
                    })
            }
        }
    }

    /// Notes the database `path` of `scope`, if the pass doesn't know it yet: its time without
    /// a whole check counts from now (the core's start for the suite's, a workspace's opening
    /// for its own).
    ///
    /// # Errors
    /// The database's errors.
    pub async fn know(&self, scope: &str, path: &str) -> Result<(), StateError> {
        let (scope, path, now) = (scope.to_string(), path.to_string(), self.now_secs());
        self.db
            .call(move |conn| {
                conn.execute(
                    "INSERT INTO integrity_databases (scope, path, since_utc) VALUES (?1, ?2, ?3)
                     ON CONFLICT DO NOTHING",
                    params![scope, path, now],
                )
                .map(|_| ())
                .map_err(|e| sql(&e))
            })
            .await
    }

    /// Starts a new cycle of `scope` from the start, even one under way, and saves it at once,
    /// with no file read: `integrity.run {full: true}` does this before anything can stop it,
    /// so a run that gives way at once still leaves its new cycle for the idle pass.
    ///
    /// # Errors
    /// The database's errors.
    pub async fn restart(&self, scope: &str) -> Result<(), StateError> {
        let scope = scope.to_string();
        self.db
            .call(move |conn| {
                let tx = conn.transaction().map_err(|e| sql(&e))?;
                let next = read_cycle(&tx, &scope)?.next();
                tx.execute(
                    "DELETE FROM integrity_partial WHERE scope = ?1",
                    params![scope],
                )
                .map_err(|e| sql(&e))?;
                tx.execute(
                    "INSERT INTO integrity_cycles (scope, cycle, running, cursor_manifest,
                             cursor_file, databases_done, skipped, last_skipped, percent,
                             last_full_utc, skipped_manifests, last_skipped_manifests)
                     VALUES (?1, ?2, 1, NULL, NULL, 0, 0, ?3, 0, ?4, 0, ?5)
                     ON CONFLICT(scope) DO UPDATE SET cycle = ?2, running = 1,
                         cursor_manifest = NULL, cursor_file = NULL, databases_done = 0,
                         skipped = 0, last_skipped = ?3, percent = 0, last_full_utc = ?4,
                         skipped_manifests = 0, last_skipped_manifests = ?5",
                    params![
                        scope,
                        next.cycle,
                        signed(next.last_skipped),
                        next.last_full,
                        signed(next.last_skipped_manifests),
                    ],
                )
                .map_err(|e| sql(&e))?;
                tx.commit().map_err(|e| sql(&e))
            })
            .await
    }

    /// One step of `target`'s cycle (module docs): at most `timing.step_bytes` read (a database
    /// alone excepted) and `timing.step_files` files looked at, ended early once `stop` says so.
    ///
    /// # Errors
    /// The database's errors; nothing is saved then, and the next step checks the same files.
    pub async fn step(
        &self,
        target: &Target,
        start: Start,
        timing: Timing,
        stop: Stop,
    ) -> Result<Report, StateError> {
        let scope = target.scope.clone();
        let (mut cycle, mut partial) = self
            .db
            .call(move |conn| Ok((read_cycle(conn, &scope)?, read_partial(conn, &scope)?)))
            .await?;
        if self.starts(&cycle, start) {
            cycle = cycle.next();
            partial = None;
        } else if !cycle.running {
            return Ok(Report {
                idle: true,
                ..Report::default()
            });
        }
        let again = {
            let kept = self.again.lock().unwrap_or_else(PoisonError::into_inner);
            let kept = kept.get(&target.scope).filter(|a| a.cycle == cycle.cycle);
            kept.cloned().unwrap_or(Again {
                cycle: cycle.cycle,
                ..Again::default()
            })
        };
        let mut walked = {
            let (target, from) = (target.clone(), cycle.clone());
            let (probe, fp) = (self.probe.clone(), self.fp.clone());
            tokio::task::spawn_blocking(move || {
                walk(&target, &from, partial, again, timing, &*probe, &fp, &*stop)
            })
            .await
            .map_err(|e| StateError::Io(format!("an integrity step's thread failed: {e}")))?
        };
        let now = self.now_secs();
        let scope = target.scope.clone();
        let mismatched = walked.looks.iter().filter_map(|look| match look.seen {
            Seen::Mismatch(kind) => Some(Mismatch {
                kind,
                r#ref: look.r#ref.clone(),
                path: look.path.clone(),
            }),
            Seen::Matches | Seen::Kept => None,
        });
        let report = Report {
            idle: false,
            checked_files: walked.files,
            checked_bytes: walked.bytes,
            found: Vec::new(),
            mismatched: mismatched.collect(),
            clean: false,
            skipped: walked.skipped,
            skipped_manifests: walked.skipped_manifests,
            cycle_done: walked.done,
            stopped: walked.stopped,
        };
        let databases: Vec<String> = target.databases.iter().map(|d| d.path.clone()).collect();
        let again = std::mem::take(&mut walked.again);
        let (found, clean) = self
            .db
            .call(move |conn| save(conn, &scope, &cycle, &walked, &databases, now))
            .await?;
        // Only now, as the cursor: a step that couldn't be saved is done again.
        self.again
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(target.scope.clone(), again);
        tracing::debug!(
            files = report.checked_files,
            bytes = report.checked_bytes,
            found = found.len(),
            skipped = report.skipped,
            skipped_manifests = report.skipped_manifests,
            cycle_done = report.cycle_done,
            stopped = report.stopped,
            "an integrity step"
        );
        if report.cycle_done {
            // A test learns here that a cycle's end was saved.
            let _ = self.fp.hit("integrity.cycle_done");
        }
        Ok(Report {
            found,
            clean,
            ..report
        })
    }

    /// `integrity.status`'s answer for `scope` (its cycle) and the findings of `scopes`, read
    /// from what the pass stored only; `paths` whether the caller may see paths.
    ///
    /// # Errors
    /// The database's errors.
    pub async fn status(
        &self,
        scope: &str,
        scopes: &[String],
        paths: bool,
        overdue_after: Duration,
    ) -> Result<Status, StateError> {
        let (scope, scopes) = (scope.to_string(), scopes.to_vec());
        let now = self.now_secs();
        let overdue_after = i64::try_from(overdue_after.as_secs()).unwrap_or(i64::MAX);
        self.db
            .call(move |conn| {
                let cycle = read_cycle(conn, &scope)?;
                let marks = vec!["?"; scopes.len()].join(", ");
                let total: i64 = conn
                    .query_row(
                        &format!(
                            "SELECT COUNT(*) FROM integrity_findings WHERE scope IN ({marks})"
                        ),
                        rusqlite::params_from_iter(scopes.iter()),
                        |r| r.get(0),
                    )
                    .map_err(|e| sql(&e))?;
                let mut stmt = conn
                    .prepare(&format!(
                        "SELECT ref, path, kind, found_utc FROM integrity_findings
                         WHERE scope IN ({marks}) ORDER BY found_utc, path LIMIT {FINDINGS_LISTED}"
                    ))
                    .map_err(|e| sql(&e))?;
                let findings = stmt
                    .query_map(rusqlite::params_from_iter(scopes.iter()), |r| {
                        let path: String = r.get(1)?;
                        Ok(Finding {
                            r#ref: r.get(0)?,
                            path: paths.then_some(path),
                            kind: Kind::parse(&r.get::<_, String>(2)?),
                            found_at: lil_schema::time::rfc3339(r.get(3)?),
                        })
                    })
                    .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
                    .map_err(|e| sql(&e))?;
                let mut stmt = conn
                    .prepare(&format!(
                        "SELECT path, since_utc, checked_utc FROM integrity_databases
                         WHERE scope IN ({marks}) ORDER BY path DESC, scope"
                    ))
                    .map_err(|e| sql(&e))?;
                let databases = stmt
                    .query_map(rusqlite::params_from_iter(scopes.iter()), |r| {
                        let path: String = r.get(0)?;
                        let since: i64 = r.get(1)?;
                        let checked: Option<i64> = r.get(2)?;
                        Ok(DatabaseCheck {
                            role: if path == SUITE_DB_PATH {
                                "suite state"
                            } else {
                                "workspace state"
                            }
                            .to_string(),
                            last_checked: checked.map(lil_schema::time::rfc3339),
                            overdue: now.saturating_sub(checked.unwrap_or(since)) > overdue_after,
                        })
                    })
                    .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
                    .map_err(|e| sql(&e))?;
                let total = u64::try_from(total).unwrap_or(0);
                let under_way = cycle.running && cycle.last_full.is_none();
                Ok(Status {
                    last_full: cycle.last_full.map(lil_schema::time::rfc3339),
                    cursor_percent: cycle.percent,
                    skipped: if under_way {
                        cycle.skipped
                    } else {
                        cycle.last_skipped
                    },
                    skipped_manifests: if under_way {
                        cycle.skipped_manifests
                    } else {
                        cycle.last_skipped_manifests
                    },
                    findings_cut: (total > findings.len() as u64).then_some(true),
                    findings,
                    findings_total: total,
                    databases,
                })
            })
            .await
    }
}

fn count(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

fn signed(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// The kept cycle of `scope` (the default before its first).
fn read_cycle(conn: &rusqlite::Connection, scope: &str) -> Result<Cycle, StateError> {
    conn.query_row(
        "SELECT cycle, running, cursor_manifest, cursor_file, databases_done, skipped,
                last_skipped, percent, last_full_utc, skipped_manifests, last_skipped_manifests
         FROM integrity_cycles WHERE scope = ?1",
        params![scope],
        |r| {
            let manifest: Option<String> = r.get(2)?;
            let file: Option<String> = r.get(3)?;
            Ok(Cycle {
                cycle: r.get(0)?,
                running: r.get::<_, i64>(1)? != 0,
                cursor: manifest.zip(file),
                databases_done: u32::try_from(r.get::<_, i64>(4)?).unwrap_or(0),
                skipped: count(r.get(5)?),
                last_skipped: count(r.get(6)?),
                percent: u8::try_from(r.get::<_, i64>(7)?).unwrap_or(0),
                last_full: r.get(8)?,
                skipped_manifests: count(r.get(9)?),
                last_skipped_manifests: count(r.get(10)?),
            })
        },
    )
    .optional()
    .map(Option::unwrap_or_default)
    .map_err(|e| sql(&e))
}

/// The file `scope`'s last step stopped in partway; none when its kept hash state doesn't read
/// (the file is then read from its start).
fn read_partial(conn: &rusqlite::Connection, scope: &str) -> Result<Option<Partial>, StateError> {
    let row = conn
        .query_row(
            "SELECT path, file_id, size, last_write, offset, hash_state, zeros, head
             FROM integrity_partial WHERE scope = ?1",
            params![scope],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<Vec<u8>>>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, Vec<u8>>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, Vec<u8>>(7)?,
                ))
            },
        )
        .optional()
        .map_err(|e| sql(&e))?;
    Ok(row.and_then(
        |(path, file_id, size, last_write, offset, state, zeros, head)| {
            let file_id = match file_id {
                Some(bytes) => Some(<[u8; 16]>::try_from(bytes.as_slice()).ok()?),
                None => None,
            };
            let (change_time, hasher) = Partial::from_blob(&state)?;
            Some(Partial {
                path,
                file_id,
                size: count(size),
                last_write,
                change_time,
                offset: count(offset),
                hasher,
                zeros: zeros != 0,
                head,
            })
        },
    ))
}

/// Saves what a step of `scope` walked, in one transaction: each path's finding made, kept or
/// dropped, the file read partway, the cycle's cursor and counts, and at the cycle's end the
/// findings it didn't find again dropped. Returns the new findings' kinds, and whether the cycle
/// ended and left the scope no finding.
fn save(
    conn: &mut rusqlite::Connection,
    scope: &str,
    from: &Cycle,
    walked: &Walked,
    databases: &[String],
    now: i64,
) -> Result<(Vec<Kind>, bool), StateError> {
    let tx = conn.transaction().map_err(|e| sql(&e))?;
    let mut found = Vec::new();
    // The paths that have a finding: only those are dropped or kept.
    let mut have: HashSet<String> = {
        let mut stmt = tx
            .prepare_cached("SELECT path FROM integrity_findings WHERE scope = ?1")
            .map_err(|e| sql(&e))?;
        stmt.query_map(params![scope], |r| r.get::<_, String>(0))
            .and_then(|rows| rows.collect::<rusqlite::Result<HashSet<_>>>())
            .map_err(|e| sql(&e))?
    };
    {
        let mut drop_one = tx
            .prepare_cached("DELETE FROM integrity_findings WHERE scope = ?1 AND path = ?2")
            .map_err(|e| sql(&e))?;
        let mut keep = tx
            .prepare_cached(
                "UPDATE integrity_findings SET cycle = ?3 WHERE scope = ?1 AND path = ?2",
            )
            .map_err(|e| sql(&e))?;
        let mut again = tx
            .prepare_cached(
                "UPDATE integrity_findings SET kind = ?3, ref = ?4, cycle = ?5
                 WHERE scope = ?1 AND path = ?2",
            )
            .map_err(|e| sql(&e))?;
        let mut make = tx
            .prepare_cached(
                "INSERT INTO integrity_findings (scope, path, kind, ref, found_utc, cycle)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT DO NOTHING",
            )
            .map_err(|e| sql(&e))?;
        for look in &walked.looks {
            let had = have.contains(&look.path);
            match &look.seen {
                Seen::Matches if had => {
                    drop_one
                        .execute(params![scope, look.path])
                        .map_err(|e| sql(&e))?;
                    have.remove(&look.path);
                }
                Seen::Kept if had => {
                    keep.execute(params![scope, look.path, from.cycle])
                        .map_err(|e| sql(&e))?;
                }
                Seen::Matches | Seen::Kept => {}
                Seen::Mismatch(kind) if had => {
                    again
                        .execute(params![
                            scope,
                            look.path,
                            kind.as_str(),
                            look.r#ref,
                            from.cycle
                        ])
                        .map_err(|e| sql(&e))?;
                }
                Seen::Mismatch(kind) => {
                    // A second look at the path in this step finds the finding made.
                    have.insert(look.path.clone());
                    let made = make
                        .execute(params![
                            scope,
                            look.path,
                            kind.as_str(),
                            look.r#ref,
                            now,
                            from.cycle
                        ])
                        .map_err(|e| sql(&e))?;
                    if made == 1 {
                        found.push(*kind);
                    }
                }
            }
        }
        let mut keep_under = tx
            .prepare_cached(
                "UPDATE integrity_findings SET cycle = ?3
                 WHERE scope = ?1 AND substr(path, 1, length(?2) + 1) = ?2 || '/'",
            )
            .map_err(|e| sql(&e))?;
        for folder in &walked.kept_under {
            keep_under
                .execute(params![scope, folder, from.cycle])
                .map_err(|e| sql(&e))?;
        }
        // Each database the pass knows, and when its check last ran to its end.
        let mut known = tx
            .prepare_cached(
                "INSERT INTO integrity_databases (scope, path, since_utc) VALUES (?1, ?2, ?3)
                 ON CONFLICT DO NOTHING",
            )
            .map_err(|e| sql(&e))?;
        for path in databases {
            known
                .execute(params![scope, path, now])
                .map_err(|e| sql(&e))?;
        }
        let mut checked = tx
            .prepare_cached(
                "UPDATE integrity_databases SET checked_utc = ?3 WHERE scope = ?1 AND path = ?2",
            )
            .map_err(|e| sql(&e))?;
        for look in &walked.looks {
            if databases.contains(&look.path) && look.seen != Seen::Kept {
                checked
                    .execute(params![scope, look.path, now])
                    .map_err(|e| sql(&e))?;
            }
        }
    }
    match &walked.partial {
        Some(p) if !walked.done => {
            tx.execute(
                "INSERT INTO integrity_partial (scope, path, file_id, size, last_write, offset,
                         hash_state, zeros, head)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(scope) DO UPDATE SET path = ?2, file_id = ?3, size = ?4,
                     last_write = ?5, offset = ?6, hash_state = ?7, zeros = ?8, head = ?9",
                params![
                    scope,
                    p.path,
                    p.file_id.map(|id| id.to_vec()),
                    signed(p.size),
                    p.last_write,
                    signed(p.offset),
                    p.state_blob(),
                    i64::from(p.zeros),
                    p.head,
                ],
            )
            .map_err(|e| sql(&e))?;
        }
        _ => {
            tx.execute(
                "DELETE FROM integrity_partial WHERE scope = ?1",
                params![scope],
            )
            .map_err(|e| sql(&e))?;
        }
    }
    let skipped = from.skipped + walked.skipped;
    let skipped_manifests = from.skipped_manifests + walked.skipped_manifests;
    let (cursor_manifest, cursor_file) = walked.cursor.clone().unzip();
    if walked.done {
        tx.execute(
            "DELETE FROM integrity_findings WHERE scope = ?1 AND cycle < ?2",
            params![scope, from.cycle],
        )
        .map_err(|e| sql(&e))?;
    }
    let done = walked.done;
    let clean = done
        && !tx
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM integrity_findings WHERE scope = ?1)",
                params![scope],
                |r| r.get::<_, bool>(0),
            )
            .map_err(|e| sql(&e))?;
    tx.execute(
        "INSERT INTO integrity_cycles (scope, cycle, running, cursor_manifest, cursor_file,
                 databases_done, skipped, last_skipped, percent, last_full_utc,
                 skipped_manifests, last_skipped_manifests)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
         ON CONFLICT(scope) DO UPDATE SET cycle = ?2, running = ?3, cursor_manifest = ?4,
             cursor_file = ?5, databases_done = ?6, skipped = ?7, last_skipped = ?8,
             percent = ?9, last_full_utc = ?10, skipped_manifests = ?11,
             last_skipped_manifests = ?12",
        params![
            scope,
            from.cycle,
            i64::from(!done),
            cursor_manifest,
            cursor_file,
            i64::from(walked.databases_done),
            signed(skipped),
            signed(if done { skipped } else { from.last_skipped }),
            i64::from(if done { 100 } else { walked.percent }),
            if done { Some(now) } else { from.last_full },
            signed(skipped_manifests),
            signed(if done {
                skipped_manifests
            } else {
                from.last_skipped_manifests
            }),
        ],
    )
    .map_err(|e| sql(&e))?;
    tx.commit().map_err(|e| sql(&e))?;
    Ok((found, clean))
}

/// The step's reads (module docs), on a blocking thread: from `from`'s cursor (and the file
/// `partial` stopped in) until the step's bytes or files run out, the cycle's files and databases
/// and then the manifests of `again` are all checked, or `stop` says so.
#[allow(
    clippy::too_many_arguments,
    reason = "the target, where to go on from and the step's limits"
)]
fn walk(
    target: &Target,
    from: &Cycle,
    partial: Option<Partial>,
    again: Again,
    timing: Timing,
    probe: &dyn Probe,
    fp: &FailPoints,
    stop: &(dyn Fn() -> bool + Send + Sync),
) -> Walked {
    let budget = timing.step_bytes.max(1);
    let mut w = Walked {
        cursor: from.cursor.clone(),
        partial,
        again,
        databases_done: from.databases_done,
        percent: from.percent,
        ..Walked::default()
    };
    let mut manifests: Vec<String> = target
        .files
        .as_ref()
        .map(|f| f.manifests.clone())
        .unwrap_or_default();
    manifests.sort();
    manifests.dedup();
    let units = manifests.len() + target.databases.len();
    let share = |done: usize| -> u8 {
        (done * 100)
            .checked_div(units)
            .map_or(0, |p| u8::try_from(p).unwrap_or(100))
    };
    let limits = Limits {
        timing,
        probe,
        fp,
        stop,
    };
    if !w.again.begun {
        if let Some(files) = &target.files
            && from.databases_done == 0
            && !walk_files(&mut w, files, &manifests, &share, &limits)
        {
            return w;
        }
        w.partial = None;
    }
    let files_units = manifests.len();
    while (w.databases_done as usize) < target.databases.len() {
        let db = &target.databases[w.databases_done as usize];
        w.percent = share(files_units + w.databases_done as usize);
        let size = probe.identity(&db.file).map_or(0, |id| id.size);
        // A database is checked whole: alone in a step when it doesn't fit what is left.
        if w.bytes > 0 && w.bytes.saturating_add(size) > budget {
            return w;
        }
        if stop() {
            w.stopped = true;
            return w;
        }
        let seen = match check_database(&db.file, fp, stop) {
            DbCheck::Stopped { .. } => {
                w.stopped = true;
                return w;
            }
            DbCheck::Unread => Seen::Kept,
            DbCheck::Ok => Seen::Matches,
            DbCheck::Failed => Seen::Mismatch(Kind::Database),
        };
        w.looks.push(Look {
            path: db.path.clone(),
            r#ref: None,
            seen,
        });
        w.bytes += size;
        w.databases_done += 1;
    }
    if let Some(files) = &target.files
        && !w.again.manifests.is_empty()
    {
        if !w.again.begun {
            w.again.begun = true;
            w.cursor = None;
        }
        let again = w.again.manifests.clone();
        if !walk_files(&mut w, files, &again, &share, &limits) {
            return w;
        }
    }
    w.done = true;
    w.percent = 100;
    w
}

/// What a step reads through, and what ends it.
struct Limits<'a> {
    timing: Timing,
    probe: &'a dyn Probe,
    fp: &'a FailPoints,
    stop: &'a (dyn Fn() -> bool + Send + Sync),
}

/// Checks the sealed files of `manifests` (in path order) from `w`'s cursor on. Whether it got
/// through them all: else the step ends here.
fn walk_files(
    w: &mut Walked,
    files: &Files,
    manifests: &[String],
    share: &dyn Fn(usize) -> u8,
    limits: &Limits<'_>,
) -> bool {
    let budget = limits.timing.step_bytes.max(1);
    for (i, manifest) in manifests.iter().enumerate() {
        let after = match &w.cursor {
            // A manifest whose files weren't listed (online-only, or unreadable) is done.
            Some((m, f)) if m == manifest && f.is_empty() => continue,
            Some((m, f)) if m == manifest => Some(f.clone()),
            Some((m, _)) if m > manifest => continue,
            _ => None,
        };
        if !w.again.begun {
            w.percent = share(i);
        }
        if w.visited >= limits.timing.step_files || w.bytes >= budget {
            return false;
        }
        if (limits.stop)() {
            w.stopped = true;
            return false;
        }
        let Some(folder) = asset_folder(manifest) else {
            continue;
        };
        let hashes = match sealed_files(limits.probe, &files.root, manifest) {
            Listed::Files(hashes) => hashes,
            Listed::Online => {
                w.visited += 1;
                w.skipped_manifests += 1;
                w.kept_under.push(folder.to_string());
                w.cursor = Some((manifest.clone(), String::new()));
                continue;
            }
            Listed::Unread => {
                if !w.again.begun {
                    w.again.manifests.push(manifest.clone());
                }
                w.visited += 1;
                w.kept_under.push(folder.to_string());
                w.cursor = Some((manifest.clone(), String::new()));
                continue;
            }
        };
        for (inner, want) in hashes {
            if after.as_ref().is_some_and(|a| inner <= *a) {
                continue;
            }
            let path = joined(folder, &inner);
            let Ok(rel) = relative(&path) else {
                continue;
            };
            if w.visited >= limits.timing.step_files || w.bytes >= budget {
                return false;
            }
            if (limits.stop)() {
                w.stopped = true;
                return false;
            }
            // The file a step stopped in is the first after the cursor; any other drops it.
            let resume = w.partial.take().filter(|p| p.path == path);
            let abs = files.root.join(rel);
            let limit = budget - w.bytes;
            w.visited += 1;
            let seen = match check_file(
                limits.probe,
                &abs,
                &path,
                &want,
                resume,
                limit,
                limits.fp,
                limits.stop,
            ) {
                Checked::Paused {
                    partial,
                    bytes,
                    stopped,
                } => {
                    w.bytes += bytes;
                    w.partial = partial.map(|p| *p);
                    w.stopped = stopped;
                    return false;
                }
                Checked::Unread => Seen::Kept,
                // The drive or the asset's folder went away: nothing says the file is gone.
                Checked::Missing if !is_there(limits.probe, &files.root, manifest) => Seen::Kept,
                Checked::Skipped => {
                    w.skipped += 1;
                    Seen::Kept
                }
                Checked::Missing => {
                    w.files += 1;
                    Seen::Mismatch(Kind::Missing)
                }
                Checked::Read { bytes, seen } => {
                    w.files += 1;
                    w.bytes += bytes;
                    seen
                }
            };
            w.looks.push(Look {
                r#ref: sealed_ref(&files.workspace_id, manifest, &inner),
                path,
                seen,
            });
            w.cursor = Some((manifest.clone(), inner));
        }
    }
    true
}

/// What a manifest lists.
enum Listed {
    /// Its sealed files, by their path in the asset folder, in path order.
    Files(Vec<(String, String)>),
    /// It is online-only: never opened.
    Online,
    /// It can't be read or parsed now.
    Unread,
}

/// The sealed files of the manifest at `manifest` (workspace-relative).
fn sealed_files(probe: &dyn Probe, root: &Path, manifest: &str) -> Listed {
    let Ok(rel) = relative(manifest) else {
        return Listed::Unread;
    };
    let abs = root.join(rel);
    let Ok(id) = probe.identity(&abs) else {
        return Listed::Unread;
    };
    if id.is_cloud_placeholder() {
        return Listed::Online;
    }
    let mut text = String::new();
    let read = probe
        .open_read(&abs)
        .and_then(|mut f| f.read_to_string(&mut text));
    if read.is_err() {
        return Listed::Unread;
    }
    match lil_schema::Manifest::parse(&text) {
        Ok((parsed, _)) => Listed::Files(parsed.view().hashes.into_iter().collect()),
        Err(_) => Listed::Unread,
    }
}

/// Whether the manifest at `manifest` (workspace-relative) can still be found.
fn is_there(probe: &dyn Probe, root: &Path, manifest: &str) -> bool {
    relative(manifest).is_ok_and(|rel| probe.identity(&root.join(rel)).is_ok())
}

/// The ref of the sealed version `inner` (a path in the asset folder) is in: its version folder
/// `v<version>/`, else none.
fn sealed_ref(workspace_id: &str, manifest: &str, inner: &str) -> Option<String> {
    let (version, _) = inner.split_once('/')?;
    let version: lil_schema::Version = version.strip_prefix('v')?.parse().ok()?;
    let folder = asset_folder(manifest)?;
    let mut parts = folder.split('/').skip(1);
    let project = parts.next()?;
    let asset = parts.nth(1)?;
    Some(
        lil_schema::AssetRef::Sealed {
            ws: workspace_id.to_string(),
            project: project.to_string(),
            asset: asset.to_string(),
            version,
            sha256: None,
        }
        .to_string(),
    )
}

/// What reading one sealed file found.
#[derive(Debug)]
enum Checked {
    /// It isn't there.
    Missing,
    /// It is online-only: never opened.
    Skipped,
    /// It couldn't be read (locked, or denied): neither a finding nor a match.
    Unread,
    /// The step's bytes ran out (`stopped` false) or `stop` said so (`stopped` true) partway:
    /// `bytes` read, and the file's state to go on from, if any was read.
    Paused {
        partial: Option<Box<Partial>>,
        bytes: u64,
        stopped: bool,
    },
    Read {
        bytes: u64,
        seen: Seen,
    },
}

/// Reads the file at `abs` (its finding's path `path`) against the SHA-256 `want` (bare hex):
/// an LFS pointer by its `oid`, else its bytes, [`BLOCK`] at a time with `stop` asked before
/// each, at most `limit` bytes, going on from `resume` when it is still the same file (module
/// docs).
#[allow(
    clippy::too_many_arguments,
    reason = "the file, its record, where to go on from and the step's limits"
)]
fn check_file(
    probe: &dyn Probe,
    abs: &Path,
    path: &str,
    want: &str,
    resume: Option<Partial>,
    limit: u64,
    fp: &FailPoints,
    stop: &(dyn Fn() -> bool + Send + Sync),
) -> Checked {
    let id = match probe.identity(abs) {
        Ok(id) => id,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Checked::Missing,
        Err(_) => return Checked::Unread,
    };
    if id.is_cloud_placeholder() {
        return Checked::Skipped;
    }
    let Ok(mut file) = probe.open_read(abs) else {
        return Checked::Unread;
    };
    let mut p = match resume.filter(|p| p.same_file(&id)) {
        Some(p) => {
            if file.seek(SeekFrom::Start(p.offset)).is_err() {
                return Checked::Unread;
            }
            p
        }
        None => Partial {
            path: path.to_string(),
            file_id: id.file_id,
            size: id.size,
            last_write: id.last_write,
            change_time: id.change_time,
            offset: 0,
            hasher: Sha256::new(),
            zeros: true,
            head: Vec::new(),
        },
    };
    let mut buf = vec![0u8; BLOCK];
    let mut bytes = 0u64;
    let paused = |p: Partial, bytes: u64, stopped: bool| Checked::Paused {
        partial: (p.offset > 0).then(|| Box::new(p)),
        bytes,
        stopped,
    };
    loop {
        if stop() {
            return paused(p, bytes, true);
        }
        if bytes >= limit {
            // At its recorded end, a file that has nothing more ends here, not in the next step.
            let mut more = [0u8; 1];
            if p.offset >= p.size && matches!(file.read(&mut more), Ok(0)) {
                break;
            }
            return paused(p, bytes, false);
        }
        let want_now = usize::try_from(limit - bytes).map_or(BLOCK, |left| left.min(BLOCK));
        let n = match file.read(&mut buf[..want_now]) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Checked::Unread,
        };
        if n == 0 {
            break;
        }
        let block = &buf[..n];
        p.hasher.update(block);
        p.zeros &= block.iter().all(|&b| b == 0);
        if p.head.len() < crate::store::write::LFS_POINTER_MAX {
            p.head.extend_from_slice(block);
        }
        let first = p.offset == 0;
        p.offset += n as u64;
        bytes += n as u64;
        if first {
            hold(fp, "integrity.mid_hash");
        }
    }
    let got = if p.offset < crate::store::write::LFS_POINTER_MAX as u64 {
        crate::store::lfs_pointer_oid(&p.head)
    } else {
        None
    }
    .unwrap_or_else(|| hex(&p.hasher.finalize()));
    let seen = if got.eq_ignore_ascii_case(want) {
        Seen::Matches
    } else if p.zeros {
        Seen::Mismatch(Kind::Damaged)
    } else {
        Seen::Mismatch(Kind::Changed)
    };
    Checked::Read { bytes, seen }
}

/// A test may hold a step here: after a file's first block (`integrity.mid_hash`), or as a
/// database's check starts (`integrity.mid_check`). It waits while the fail point `name` errs,
/// for at most [`HOLD_AT_MOST`] ([`FailPoints::hold_ran_out`]).
fn hold(fp: &FailPoints, name: &str) {
    let until = std::time::Instant::now() + HOLD_AT_MOST;
    while fp.hit(name).is_err() {
        if std::time::Instant::now() >= until {
            fp.hold_ran_out(name);
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// What [`check_database`] found.
#[derive(Debug, PartialEq, Eq)]
enum DbCheck {
    Ok,
    /// It failed, or the file isn't a database.
    Failed,
    /// It couldn't be opened or read (busy, missing): not checked.
    Unread,
    /// `stop` turned true while it ran and it ended without finishing; `interrupted` when it
    /// ended with SQLite's interrupted result. A check that finished first is kept as it is.
    Stopped {
        interrupted: bool,
    },
}

/// SQLite's full check, `PRAGMA integrity_check`, on `file` through a read-only connection of its
/// own, interrupted once `stop` says so. Unlike `quick_check`, it compares each index with its
/// table. The watcher starts before the query, and once `stop` is true it interrupts
/// again every millisecond until the query ends: SQLite forgets an interrupt that comes before
/// a statement starts.
fn check_database(
    file: &Path,
    fp: &FailPoints,
    stop: &(dyn Fn() -> bool + Send + Sync),
) -> DbCheck {
    use rusqlite::OpenFlags;
    if !file.is_file() {
        return DbCheck::Unread;
    }
    let corrupt = |e: &rusqlite::Error| {
        matches!(
            e.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase)
        )
    };
    let conn = match rusqlite::Connection::open_with_flags(
        file,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) {
        Ok(conn) => conn,
        Err(e) if corrupt(&e) => return DbCheck::Failed,
        Err(_) => return DbCheck::Unread,
    };
    hold(fp, "integrity.mid_check");
    let interrupt = conn.get_interrupt_handle();
    let finished = std::sync::atomic::AtomicBool::new(false);
    let stopped = std::sync::atomic::AtomicBool::new(false);
    let watching = std::sync::Barrier::new(2);
    let result = std::thread::scope(|s| {
        s.spawn(|| {
            watching.wait();
            while !finished.load(Ordering::SeqCst) {
                if stopped.load(Ordering::SeqCst) || stop() {
                    stopped.store(true, Ordering::SeqCst);
                    interrupt.interrupt();
                    std::thread::sleep(Duration::from_millis(1));
                } else {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        });
        watching.wait();
        let result = conn.prepare("PRAGMA integrity_check").and_then(|mut stmt| {
            stmt.query_map([], |r| r.get::<_, String>(0))
                .and_then(|rows| rows.collect::<rusqlite::Result<Vec<String>>>())
        });
        finished.store(true, Ordering::SeqCst);
        result
    });
    // A check that finished before the interrupt took is kept: only one that didn't finish
    // is stopped.
    if stopped.load(Ordering::SeqCst) && result.is_err() {
        let interrupted = matches!(
            &result,
            Err(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted)
        );
        return DbCheck::Stopped { interrupted };
    }
    match result {
        Ok(rows) if rows.len() == 1 && rows[0] == "ok" => DbCheck::Ok,
        Ok(_) => DbCheck::Failed,
        Err(e) if corrupt(&e) => DbCheck::Failed,
        Err(_) => DbCheck::Unread,
    }
}

/// How long the core has been idle for the pass (OPS-109), and whether a call has started
/// since a step began: told by the dispatcher of every call ([`Activity::call_started`],
/// [`Activity::call_ended`]) and asked, through `busy`, whether a job, a backup, a restore or a
/// reconnect (or Sync) runs now. The clock and `busy` are given, so a test drives both.
pub struct Activity {
    clock: Arc<dyn Clock>,
    busy: Arc<dyn Fn() -> bool + Send + Sync>,
    /// Every call's start counts one.
    calls: AtomicU64,
    in_flight: AtomicUsize,
    counted_in_flight: AtomicUsize,
    /// The monotonic time something last held the pass off: a counted call's start or end, or
    /// `busy` seen true; the start of the core at first.
    last: Mutex<Duration>,
}

impl std::fmt::Debug for Activity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Activity")
            .field("calls", &self.calls)
            .field("in_flight", &self.in_flight)
            .finish_non_exhaustive()
    }
}

impl Activity {
    /// Idle since now.
    pub fn new(clock: Arc<dyn Clock>, busy: Arc<dyn Fn() -> bool + Send + Sync>) -> Arc<Activity> {
        let now = clock.monotonic();
        Arc::new(Activity {
            clock,
            busy,
            calls: AtomicU64::new(0),
            in_flight: AtomicUsize::new(0),
            counted_in_flight: AtomicUsize::new(0),
            last: Mutex::new(now),
        })
    }

    fn touch(&self) {
        let now = self.clock.monotonic();
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        *last = (*last).max(now);
    }

    /// A call started; `counted` unless it is a `read` from a `ui:*` session (OPS-109).
    pub fn call_started(&self, counted: bool) {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        if counted {
            self.counted_in_flight.fetch_add(1, Ordering::SeqCst);
            self.touch();
        }
    }

    /// The call [`Activity::call_started`] told of ended.
    pub fn call_ended(&self, counted: bool) {
        if counted {
            self.touch();
            self.counted_in_flight.fetch_sub(1, Ordering::SeqCst);
        }
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
    }

    /// How many calls have started: a step that began at one count yields once it moves.
    pub fn calls(&self) -> u64 {
        self.calls.load(Ordering::SeqCst)
    }

    /// Whether a job, a backup or a restore runs now (a step yields to it).
    pub fn busy(&self) -> bool {
        (self.busy)()
    }

    /// How long nothing has held the pass off; `None` while something does now (a call in
    /// flight, a job, a backup), which also starts the idle time again for the counted ones.
    /// [`crate::lifecycle::Lifecycle::quiet_for`] is another measure: it needs a connected app,
    /// and every call starts it again.
    pub fn idle_for(&self) -> Option<Duration> {
        if self.counted_in_flight.load(Ordering::SeqCst) > 0 || self.busy() {
            self.touch();
            return None;
        }
        if self.in_flight.load(Ordering::SeqCst) > 0 {
            return None;
        }
        let last = *self.last.lock().unwrap_or_else(PoisonError::into_inner);
        Some(self.clock.monotonic().saturating_sub(last))
    }
}

#[cfg(test)]
mod tests {
    mod second_look;

    use std::sync::atomic::AtomicBool;

    use lil_platform::fs::{FileIdentity, SystemProbe, VolumeInfo};
    use lil_testkit::damaged_index::{db_check, leave_a_job_out_of_its_index};
    use serde_json::json;

    use super::*;

    /// A probe that says the files named are online-only and panics when one is opened, and
    /// fails to open those `unreadable` names. The folder `goes_away` can't be reached any more
    /// once a file in it was `opened`.
    #[derive(Debug, Default)]
    struct Cloud {
        placeholders: Vec<PathBuf>,
        unreadable: Mutex<Vec<PathBuf>>,
        opened: Mutex<Vec<PathBuf>>,
        goes_away: Mutex<Option<PathBuf>>,
    }

    impl Probe for Cloud {
        fn identity(&self, path: &Path) -> io::Result<FileIdentity> {
            if let Some(folder) = &*self.goes_away.lock().unwrap()
                && path.starts_with(folder)
                && self
                    .opened
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|p| p.starts_with(folder))
            {
                return Err(io::Error::from(io::ErrorKind::NotFound));
            }
            let mut id = SystemProbe.identity(path)?;
            if self.placeholders.iter().any(|p| p == path) {
                id.attributes |= lil_platform::fs::PLACEHOLDER_ATTRIBUTES;
            }
            Ok(id)
        }

        fn volume_info(&self, path: &Path) -> io::Result<VolumeInfo> {
            SystemProbe.volume_info(path)
        }

        fn open_read(&self, path: &Path) -> io::Result<std::fs::File> {
            assert!(
                !self.placeholders.iter().any(|p| p == path),
                "an online-only file was opened"
            );
            if self.unreadable.lock().unwrap().iter().any(|p| p == path) {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }
            self.opened.lock().unwrap().push(path.to_path_buf());
            SystemProbe.open_read(path)
        }
    }

    fn sha(bytes: &[u8]) -> String {
        hex(&Sha256::digest(bytes))
    }

    fn put(path: &Path, bytes: &[u8]) {
        lil_testkit::files::write_file(path, bytes);
    }

    /// Takes a file out of the test's workspace: moved into the test's own temporary folder,
    /// beside the workspace, so the pass finds it missing and nothing is hard-deleted.
    fn remove(path: &Path) {
        static TAKEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let projects = path
            .ancestors()
            .find(|p| p.file_name().is_some_and(|n| n == "projects"))
            .expect("a file in a workspace's projects");
        let beside = projects
            .parent()
            .and_then(Path::parent)
            .expect("the test's folder");
        let n = TAKEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        crate::store::fsops::move_new(path, &beside.join(format!("taken-out-{n}"))).unwrap();
    }

    /// A workspace of two assets whose manifests record `files` (asset id, path in the asset
    /// folder, bytes), each written as recorded.
    struct Ws {
        _dir: tempfile::TempDir,
        root: PathBuf,
        manifests: Vec<String>,
    }

    fn workspace(files: &[(&str, &str, &[u8])]) -> Ws {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("ws");
        let mut by_asset: std::collections::BTreeMap<
            &str,
            serde_json::Map<String, serde_json::Value>,
        > = std::collections::BTreeMap::new();
        for (asset, inner, bytes) in files {
            let folder = root.join("projects").join("p").join("assets").join(asset);
            put(&folder.join(inner), bytes);
            by_asset.entry(asset).or_default().insert(
                (*inner).to_string(),
                json!(format!("sha256:{}", sha(bytes))),
            );
        }
        let mut manifests = Vec::new();
        for (asset, hashes) in by_asset {
            let rel = format!("projects/p/assets/{asset}/{asset}.manifest.json");
            put(
                &root.join(relative(&rel).unwrap()),
                json!({"asset_id": asset, "project": "p", "hashes": hashes})
                    .to_string()
                    .as_bytes(),
            );
            manifests.push(rel);
        }
        Ws {
            _dir: dir,
            root,
            manifests,
        }
    }

    struct Fx {
        _env: lil_testkit::TestEnv,
        states: crate::state::StateRegistry,
        clock: Arc<lil_testkit::FakeClock>,
        fp: Arc<FailPoints>,
    }

    fn fx() -> Fx {
        let env = lil_testkit::TestEnv::new();
        let states = crate::state::StateRegistry::open(&env.env, Arc::new(|_: &str| {})).unwrap();
        Fx {
            _env: env,
            states,
            clock: lil_testkit::FakeClock::new(),
            fp: FailPoints::none(),
        }
    }

    impl Fx {
        fn pass(&self, probe: Arc<dyn Probe>) -> Pass {
            Pass::new(
                self.states.suite_db(),
                probe,
                self.fp.clone(),
                self.clock.clone(),
            )
        }
    }

    fn never() -> Stop {
        Arc::new(|| false)
    }

    /// The default timing, with steps of at most `n` bytes.
    fn bytes(n: u64) -> Timing {
        Timing {
            step_bytes: n,
            ..Timing::default()
        }
    }

    /// Bytes no file of zeros or LFS pointer looks like.
    fn pattern(n: usize, seed: u8) -> Vec<u8> {
        (0..n)
            .map(|i| u8::try_from(i % 251).unwrap().wrapping_add(seed) | 1)
            .collect()
    }

    fn target(ws: &Ws, databases: Vec<Database>) -> Target {
        Target {
            scope: "0123456789abcdef".into(),
            files: Some(Files {
                root: ws.root.clone(),
                workspace_id: "0123456789abcdef".into(),
                manifests: ws.manifests.clone(),
            }),
            databases,
        }
    }

    /// A database whose `quick_check` fails: an index whose pages are overwritten.
    fn broken_db(path: &Path) {
        let conn = rusqlite::Connection::open(path).unwrap();
        conn.execute_batch(
            "PRAGMA page_size = 1024; CREATE TABLE t (a TEXT); CREATE INDEX ta ON t (a);",
        )
        .unwrap();
        for i in 0..400 {
            conn.execute("INSERT INTO t VALUES (?1)", params![format!("row {i:05}")])
                .unwrap();
        }
        drop(conn);
        let mut bytes = std::fs::read(path).unwrap();
        let half = bytes.len() / 2;
        // Every page after the schema's: the table's and the index's b-trees.
        for b in bytes.iter_mut().skip(2 * 1024).take(half) {
            *b = 0x5a;
        }
        put(path, &bytes);
        let conn = rusqlite::Connection::open(path).unwrap();
        let ok: Result<String, _> = conn.query_row("PRAGMA quick_check", [], |r| r.get(0));
        assert!(!matches!(ok, Ok(ref s) if s == "ok"), "{ok:?}");
    }

    /// An index that misses a row is damage only SQLite's full check sees: `quick_check` says
    /// `ok`, and the pass finds the database all the same.
    #[tokio::test] // spec: OPS-109
    async fn a_database_whose_index_misses_a_row_is_found() {
        let fx = fx();
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("state.db");
        let fatal: crate::state::OnFatal = Arc::new(|_: &str| {});
        drop(StateDb::open(&db, crate::state::StateScope::Workspace, fatal).unwrap());
        leave_a_job_out_of_its_index(&db);
        assert_eq!(db_check(&db, "quick_check"), "ok");
        assert_eq!(
            db_check(&db, "integrity_check"),
            "row 1 missing from index jobs_idem"
        );
        let t = Target {
            scope: "0123456789abcdef".into(),
            files: None,
            databases: vec![Database {
                path: WORKSPACE_DB_PATH.into(),
                file: db,
            }],
        };
        let pass = fx.pass(Arc::new(SystemProbe));
        let report = run_cycle(&pass, &t, Start::Begin).await;
        assert_eq!(report.found, [Kind::Database], "{report:?}");
        fx.states.close();
    }

    async fn run_cycle(pass: &Pass, target: &Target, start: Start) -> Report {
        let mut total = Report::default();
        let mut start = start;
        loop {
            let r = pass
                .step(target, start, Timing::default(), never())
                .await
                .unwrap();
            start = Start::Continue;
            total.checked_files += r.checked_files;
            total.found.extend(r.found);
            total.mismatched.extend(r.mismatched);
            total.clean = r.clean;
            total.skipped += r.skipped;
            total.skipped_manifests += r.skipped_manifests;
            if r.cycle_done || r.idle {
                total.cycle_done = r.cycle_done;
                return total;
            }
        }
    }

    /// A changed sealed file, a missing one, a damaged one (all zeros) and a database that fails
    /// its check are each found once: a second cycle finds them again and raises nothing new,
    /// and nothing is ever written to the files.
    #[tokio::test] // spec: OPS-109, CORE-034
    async fn each_mismatch_is_found_once_and_nothing_is_repaired() {
        let fx = fx();
        let ws = workspace(&[
            ("a", "v1.0.0/ok.png", b"fine"),
            ("a", "v1.0.0/changed.png", b"before"),
            ("b", "v2.0.0/gone.png", b"here"),
            ("b", "v2.0.0/zeros.png", b"real bytes"),
        ]);
        let folder = |a: &str| ws.root.join("projects").join("p").join("assets").join(a);
        put(&folder("a").join("v1.0.0").join("changed.png"), b"after");
        remove(&folder("b").join("v2.0.0").join("gone.png"));
        put(&folder("b").join("v2.0.0").join("zeros.png"), &[0u8; 10]);
        let db = ws.root.parent().unwrap().join("broken.db");
        broken_db(&db);
        let good = ws.root.parent().unwrap().join("good.db");
        rusqlite::Connection::open(&good)
            .unwrap()
            .execute_batch("CREATE TABLE t (a);")
            .unwrap();
        let t = target(
            &ws,
            vec![
                Database {
                    path: WORKSPACE_DB_PATH.into(),
                    file: db.clone(),
                },
                Database {
                    path: SUITE_DB_PATH.into(),
                    file: good,
                },
            ],
        );
        let before = std::fs::read(folder("a").join("v1.0.0").join("changed.png")).unwrap();
        let db_before = std::fs::read(&db).unwrap();
        let pass = fx.pass(Arc::new(SystemProbe));
        let first = run_cycle(&pass, &t, Start::Begin).await;
        assert!(first.cycle_done);
        let mut kinds = first.found.clone();
        kinds.sort_by_key(|k| k.as_str());
        assert_eq!(
            kinds,
            [Kind::Changed, Kind::Damaged, Kind::Database, Kind::Missing]
        );
        let status = pass
            .status(&t.scope, std::slice::from_ref(&t.scope), true, DB_OVERDUE)
            .await
            .unwrap();
        let mut found: Vec<(Option<String>, Kind, Option<String>)> = status
            .findings
            .iter()
            .map(|f| (f.path.clone(), f.kind, f.r#ref.clone()))
            .collect();
        found.sort();
        assert_eq!(
            found,
            [
                (Some(WORKSPACE_DB_PATH.into()), Kind::Database, None),
                (
                    Some("projects/p/assets/a/v1.0.0/changed.png".into()),
                    Kind::Changed,
                    Some("lil://0123456789abcdef/p/a@1.0.0".into())
                ),
                (
                    Some("projects/p/assets/b/v2.0.0/gone.png".into()),
                    Kind::Missing,
                    Some("lil://0123456789abcdef/p/b@2.0.0".into())
                ),
                (
                    Some("projects/p/assets/b/v2.0.0/zeros.png".into()),
                    Kind::Damaged,
                    Some("lil://0123456789abcdef/p/b@2.0.0".into())
                ),
            ]
        );
        assert_eq!(status.findings_total, 4);
        assert_eq!(status.cursor_percent, 100);
        assert!(status.last_full.is_some());
        // Found again by a later cycle: the same four, nothing new.
        fx.clock.advance(Duration::from_secs(60));
        let second = run_cycle(&pass, &t, Start::Begin).await;
        assert!(second.cycle_done && second.found.is_empty(), "{second:?}");
        let again = pass
            .status(&t.scope, std::slice::from_ref(&t.scope), false, DB_OVERDUE)
            .await
            .unwrap();
        assert_eq!(again.findings_total, 4);
        assert!(again.findings.iter().all(|f| f.path.is_none()));
        assert_eq!(
            again
                .findings
                .iter()
                .map(|f| &f.found_at)
                .collect::<Vec<_>>(),
            status
                .findings
                .iter()
                .map(|f| &f.found_at)
                .collect::<Vec<_>>(),
            "found_at stays"
        );
        // Nothing repaired.
        assert_eq!(
            std::fs::read(folder("a").join("v1.0.0").join("changed.png")).unwrap(),
            before
        );
        assert!(!folder("b").join("v2.0.0").join("gone.png").exists());
        assert_eq!(std::fs::read(&db).unwrap(), db_before);
        // Put right, a finding goes at its next check; one whose version is gone goes at the
        // cycle's end.
        put(&folder("a").join("v1.0.0").join("changed.png"), b"before");
        let mut gone = t.clone();
        gone.files
            .as_mut()
            .unwrap()
            .manifests
            .retain(|m| !m.contains("/b/"));
        gone.databases.truncate(1);
        run_cycle(&pass, &gone, Start::Begin).await;
        let left = pass
            .status(&t.scope, std::slice::from_ref(&t.scope), true, DB_OVERDUE)
            .await
            .unwrap();
        assert_eq!(
            left.findings
                .iter()
                .map(|f| f.path.clone().unwrap())
                .collect::<Vec<_>>(),
            [WORKSPACE_DB_PATH]
        );
        fx.states.close();
    }

    /// A step stops at its budget and saves its cursor; a pass over the same database after a
    /// restart (a new registry) goes on from it, reading no file twice.
    #[tokio::test] // spec: OPS-109
    async fn the_cursor_survives_a_restart() {
        let env = lil_testkit::TestEnv::new();
        let ws = workspace(&[
            ("a", "v1.0.0/1.png", &[1u8; 100]),
            ("a", "v1.0.0/2.png", &[2u8; 100]),
            ("b", "v1.0.0/3.png", &[3u8; 100]),
            ("b", "v1.0.0/4.png", &[4u8; 100]),
        ]);
        let t = target(&ws, Vec::new());
        let read = |probe: &Cloud| -> Vec<String> {
            probe
                .opened
                .lock()
                .unwrap()
                .iter()
                .filter(|p| p.extension().is_some_and(|e| e == "png"))
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        let clock = lil_testkit::FakeClock::new();
        let fp = FailPoints::none();
        let first = Arc::new(Cloud::default());
        {
            let states =
                crate::state::StateRegistry::open(&env.env, Arc::new(|_: &str| {})).unwrap();
            let pass = Pass::new(states.suite_db(), first.clone(), fp.clone(), clock.clone());
            let r = pass
                .step(&t, Start::Begin, bytes(200), never())
                .await
                .unwrap();
            assert_eq!((r.checked_files, r.cycle_done), (2, false), "{r:?}");
            let cycle = pass.cycle(&t.scope).await.unwrap();
            assert_eq!(
                cycle.cursor,
                Some((ws.manifests[0].clone(), "v1.0.0/2.png".into()))
            );
            // The first of two manifests is done.
            assert_eq!(cycle.percent, 50);
            states.close();
        }
        assert_eq!(read(&first), ["1.png", "2.png"]);
        let second = Arc::new(Cloud::default());
        let states = crate::state::StateRegistry::open(&env.env, Arc::new(|_: &str| {})).unwrap();
        let pass = Pass::new(states.suite_db(), second.clone(), fp, clock.clone());
        let status = pass
            .status(&t.scope, std::slice::from_ref(&t.scope), true, DB_OVERDUE)
            .await
            .unwrap();
        assert_eq!((status.cursor_percent, status.last_full), (50, None));
        let r = pass
            .step(&t, Start::Continue, Timing::default(), never())
            .await
            .unwrap();
        assert!(r.cycle_done && r.checked_files == 2, "{r:?}");
        assert_eq!(read(&second), ["3.png", "4.png"]);
        // Ended, the cycle isn't due again for 30 days; then it is.
        let idle = pass
            .step(
                &t,
                Start::IfDue { every: CYCLE_EVERY },
                Timing::default(),
                never(),
            )
            .await
            .unwrap();
        assert!(idle.idle, "{idle:?}");
        clock.advance(CYCLE_EVERY);
        assert!(
            pass.due(&t.scope, Start::IfDue { every: CYCLE_EVERY })
                .await
                .unwrap()
        );
        states.close();
    }

    /// An online-only file is never opened: it is skipped and counted, and its earlier finding
    /// stays; an online-only manifest's files' findings stay too.
    #[tokio::test] // spec: OPS-109
    async fn an_online_only_file_is_skipped_and_counted_never_read() {
        let fx = fx();
        let ws = workspace(&[
            ("a", "v1.0.0/here.png", b"here"),
            ("a", "v1.0.0/cloud.png", b"cloud"),
        ]);
        let cloud = ws
            .root
            .join("projects")
            .join("p")
            .join("assets")
            .join("a")
            .join("v1.0.0")
            .join("cloud.png");
        let t = target(&ws, Vec::new());
        // First a finding of it, while it is on this PC.
        put(&cloud, b"changed");
        let pass = fx.pass(Arc::new(SystemProbe));
        assert_eq!(
            run_cycle(&pass, &t, Start::Begin).await.found,
            [Kind::Changed]
        );
        let probe = Arc::new(Cloud {
            placeholders: vec![cloud.clone()],
            ..Cloud::default()
        });
        let pass = fx.pass(probe.clone());
        let r = run_cycle(&pass, &t, Start::Begin).await;
        assert_eq!((r.skipped, r.found.len()), (1, 0), "{r:?}");
        assert!(!probe.opened.lock().unwrap().contains(&cloud));
        let status = pass
            .status(&t.scope, std::slice::from_ref(&t.scope), true, DB_OVERDUE)
            .await
            .unwrap();
        assert_eq!(
            (status.skipped, status.findings_total),
            (1, 1),
            "{status:?}"
        );
        // An online-only manifest: never opened, counted apart, its files' findings kept.
        let manifest = ws.root.join(relative(&ws.manifests[0]).unwrap());
        let probe = Arc::new(Cloud {
            placeholders: vec![manifest.clone()],
            ..Cloud::default()
        });
        let pass = fx.pass(probe.clone());
        let r = run_cycle(&pass, &t, Start::Begin).await;
        assert_eq!((r.skipped, r.checked_files), (0, 0), "{r:?}");
        assert!(probe.opened.lock().unwrap().is_empty());
        let status = pass
            .status(&t.scope, std::slice::from_ref(&t.scope), true, DB_OVERDUE)
            .await
            .unwrap();
        assert_eq!(
            (
                status.skipped,
                status.skipped_manifests,
                status.findings_total
            ),
            (0, 1, 1),
            "{status:?}"
        );
        fx.states.close();
    }

    /// `stop` ends a step between two blocks of a file: the cursor stays before it, and the next
    /// step goes on from where it stopped, reading no byte twice.
    #[tokio::test] // spec: OPS-109
    async fn a_step_yields_between_two_blocks() {
        let fx = fx();
        let big = vec![7u8; BLOCK * 3];
        let ws = workspace(&[("a", "v1.0.0/1.png", b"one"), ("a", "v1.0.0/2.png", &big)]);
        let t = target(&ws, Vec::new());
        let pass = fx.pass(Arc::new(SystemProbe));
        // Asked once before the first file, once before its block and once after it, once
        // before the second file, and once before its first block: then it says stop.
        let asked = Arc::new(AtomicUsize::new(0));
        let stop: Stop = {
            let asked = asked.clone();
            Arc::new(move || asked.fetch_add(1, Ordering::SeqCst) >= 6)
        };
        let r = pass
            .step(&t, Start::Begin, Timing::default(), stop)
            .await
            .unwrap();
        assert!(r.stopped && !r.cycle_done, "{r:?}");
        assert_eq!(r.checked_files, 1);
        assert_eq!(r.checked_bytes, 3 + BLOCK as u64);
        let cycle = pass.cycle(&t.scope).await.unwrap();
        assert_eq!(
            cycle.cursor,
            Some((ws.manifests[0].clone(), "v1.0.0/1.png".into()))
        );
        let r = pass
            .step(&t, Start::Continue, Timing::default(), never())
            .await
            .unwrap();
        assert!(r.cycle_done && r.checked_files == 1, "{r:?}");
        assert_eq!(r.checked_bytes, big.len() as u64 - BLOCK as u64);
        assert_eq!(r.found, [], "it matches");
        fx.states.close();
    }

    /// A file larger than a step is read across steps, some ended by their bytes, some by
    /// `stop`, and across restarts (its hash state kept in the database): every byte is read
    /// once, no step reads more than its bytes, and the verdicts are right.
    #[tokio::test] // spec: OPS-109
    async fn a_file_larger_than_a_step_is_hashed_once_across_interruptions() {
        let env = lil_testkit::TestEnv::new();
        let good = pattern(2 * BLOCK + 4321, 3);
        let bad = pattern(BLOCK + 999, 7);
        let ws = workspace(&[
            ("a", "v1.0.0/good.bin", &good),
            ("a", "v1.0.0/bad.bin", &bad),
        ]);
        let mut changed = bad.clone();
        changed[10] ^= 0xff;
        put(
            &ws.root.join("projects/p/assets/a/v1.0.0/bad.bin"),
            &changed,
        );
        let t = target(&ws, Vec::new());
        let (clock, fp) = (lil_testkit::FakeClock::new(), FailPoints::none());
        let limit = 700_001;
        let (mut read, mut steps, mut found) = (0u64, 0u32, Vec::new());
        let mut start = Start::Begin;
        'cycle: loop {
            // Three steps on a registry, then a restart.
            let states =
                crate::state::StateRegistry::open(&env.env, Arc::new(|_: &str| {})).unwrap();
            let pass = Pass::new(
                states.suite_db(),
                Arc::new(SystemProbe),
                fp.clone(),
                clock.clone(),
            );
            for k in 0..3 {
                // The middle one is stopped after its first block.
                let stop: Stop = if k == 1 {
                    let asked = Arc::new(AtomicUsize::new(0));
                    Arc::new(move || asked.fetch_add(1, Ordering::SeqCst) >= 3)
                } else {
                    never()
                };
                let r = pass.step(&t, start, bytes(limit), stop).await.unwrap();
                start = Start::Continue;
                steps += 1;
                assert!(r.checked_bytes <= limit, "{r:?}");
                read += r.checked_bytes;
                found.extend(r.found);
                if r.cycle_done {
                    states.close();
                    break 'cycle;
                }
            }
            states.close();
            assert!(steps < 60, "it never ends");
        }
        assert_eq!(
            read,
            (good.len() + bad.len()) as u64,
            "every byte read once"
        );
        assert!(steps >= 5, "{steps} steps");
        assert_eq!(found, [Kind::Changed]);
    }

    /// A file that changed since a step stopped in it is read again from its start.
    #[tokio::test] // spec: OPS-109
    async fn a_file_changed_since_a_step_stopped_in_it_is_read_from_its_start() {
        let fx = fx();
        let first = pattern(2 * BLOCK, 5);
        let ws = workspace(&[("a", "v1.0.0/f.bin", &first)]);
        let t = target(&ws, Vec::new());
        let pass = fx.pass(Arc::new(SystemProbe));
        let r = pass
            .step(&t, Start::Begin, bytes(BLOCK as u64), never())
            .await
            .unwrap();
        assert_eq!(
            (r.checked_bytes, r.checked_files),
            (BLOCK as u64, 0),
            "{r:?}"
        );
        let other = pattern(2 * BLOCK + 10, 9);
        put(&ws.root.join("projects/p/assets/a/v1.0.0/f.bin"), &other);
        let r = pass
            .step(&t, Start::Continue, Timing::default(), never())
            .await
            .unwrap();
        assert_eq!(r.checked_bytes, other.len() as u64, "{r:?}");
        assert_eq!(r.found, [Kind::Changed]);
        fx.states.close();
    }

    /// A file or a manifest that can't be read now keeps the finding it has, through a cycle's
    /// end, and raises nothing again once it reads again.
    #[tokio::test] // spec: OPS-109
    async fn what_cant_be_read_keeps_its_finding() {
        let fx = fx();
        let ws = workspace(&[("a", "v1.0.0/x.png", b"before")]);
        let file = ws.root.join("projects/p/assets/a/v1.0.0/x.png");
        put(&file, b"after");
        let t = target(&ws, Vec::new());
        let probe = Arc::new(Cloud::default());
        let pass = fx.pass(probe.clone());
        assert_eq!(
            run_cycle(&pass, &t, Start::Begin).await.found,
            [Kind::Changed]
        );
        let manifest = ws.root.join(relative(&ws.manifests[0]).unwrap());
        for unreadable in [&file, &manifest] {
            *probe.unreadable.lock().unwrap() = vec![unreadable.clone()];
            let r = run_cycle(&pass, &t, Start::Begin).await;
            assert!(r.cycle_done && r.found.is_empty(), "{r:?}");
            assert_eq!(r.checked_files, 0, "{r:?}");
            let status = pass
                .status(&t.scope, std::slice::from_ref(&t.scope), true, DB_OVERDUE)
                .await
                .unwrap();
            assert_eq!(status.findings_total, 1, "{}", unreadable.display());
        }
        probe.unreadable.lock().unwrap().clear();
        let r = run_cycle(&pass, &t, Start::Begin).await;
        assert_eq!((r.checked_files, r.found.len()), (1, 0), "{r:?}");
        fx.states.close();
    }

    /// The files of an asset whose folder goes away after its manifest was read aren't missing:
    /// none is found, a finding one has stays as it is, so the cycle isn't clean, and the cycle
    /// goes on with the next asset and ends, however the steps fall. (A file gone beside its
    /// manifest is `missing`: [`each_mismatch_is_found_once_and_nothing_is_repaired`].)
    #[tokio::test] // spec: OPS-109
    async fn a_folder_that_goes_away_during_a_check_has_no_missing_files() {
        let fx = fx();
        let ws = workspace(&[
            ("a", "v1.0.0/x.png", b"before"),
            ("a", "v1.0.0/y.png", b"fine"),
            ("b", "v1.0.0/z.png", b"fine too"),
        ]);
        let folder = ws.root.join("projects").join("p").join("assets").join("a");
        let changed = folder.join("v1.0.0").join("x.png");
        put(&changed, b"after");
        let t = target(&ws, Vec::new());
        let probe = Arc::new(Cloud::default());
        let pass = fx.pass(probe.clone());
        assert_eq!(
            run_cycle(&pass, &t, Start::Begin).await.found,
            [Kind::Changed]
        );
        *probe.goes_away.lock().unwrap() = Some(folder);
        for step_files in [Timing::default().step_files, 1] {
            probe.opened.lock().unwrap().clear();
            let timing = Timing {
                step_files,
                ..Timing::default()
            };
            let (mut start, mut checked, mut steps) = (Start::Begin, 0, 0);
            let last = loop {
                let r = pass.step(&t, start, timing, never()).await.unwrap();
                start = Start::Continue;
                checked += r.checked_files;
                steps += 1;
                assert!(r.found.is_empty() && r.mismatched.is_empty(), "{r:?}");
                assert!(steps < 10, "the cycle doesn't end: {r:?}");
                if r.cycle_done {
                    break r;
                }
            };
            assert!(!last.clean, "x.png's finding stays: {last:?}");
            assert_eq!(checked, 1, "only the other asset's file was checked");
            let status = pass
                .status(&t.scope, std::slice::from_ref(&t.scope), true, DB_OVERDUE)
                .await
                .unwrap();
            let kinds: Vec<Kind> = status.findings.iter().map(|f| f.kind).collect();
            assert_eq!(kinds, [Kind::Changed]);
        }
        *probe.goes_away.lock().unwrap() = None;
        put(&changed, b"before");
        let r = run_cycle(&pass, &t, Start::Begin).await;
        assert!(r.clean, "{r:?}");
        assert_eq!(r.checked_files, 3, "{r:?}");
        fx.states.close();
    }

    /// An online-only manifest is counted once in its cycle, however the steps fall around it,
    /// and counts toward a step's files.
    #[tokio::test] // spec: OPS-109
    async fn an_online_only_manifest_is_counted_once_a_cycle() {
        let fx = fx();
        let ws = workspace(&[
            ("a", "v1.0.0/1.png", b"1"),
            ("b", "v1.0.0/2.png", b"2"),
            ("c", "v1.0.0/3.png", b"3"),
        ]);
        let t = target(&ws, Vec::new());
        let b = ws.root.join(relative(&ws.manifests[1]).unwrap());
        let pass = fx.pass(Arc::new(Cloud {
            placeholders: vec![b],
            ..Cloud::default()
        }));
        let one = Timing {
            step_files: 1,
            ..Timing::default()
        };
        let mut start = Start::Begin;
        let mut each = Vec::new();
        loop {
            let r = pass.step(&t, start, one, never()).await.unwrap();
            start = Start::Continue;
            each.push((r.checked_files, r.skipped_manifests));
            if r.cycle_done {
                break;
            }
        }
        assert_eq!(each, [(1, 0), (0, 1), (1, 0)]);
        let status = pass
            .status(&t.scope, std::slice::from_ref(&t.scope), true, DB_OVERDUE)
            .await
            .unwrap();
        assert_eq!(status.skipped_manifests, 1, "{status:?}");
        fx.states.close();
    }

    /// The saved hash state carries the sha2 that wrote it: the tag names the sha2 `lil-core`
    /// builds with, so a new sha2 can't read an old state as its own.
    #[test]
    fn the_hash_state_tag_names_this_sha2() {
        let lock =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock"))
                .unwrap();
        let core = lock
            .split("[[package]]")
            .find(|p| p.contains("name = \"lil-core\""))
            .unwrap();
        let named = core
            .lines()
            .map(|l| l.trim().trim_matches(|c| c == '"' || c == ','))
            .find(|l| *l == "sha2" || l.starts_with("sha2 "))
            .unwrap();
        let version = match named.strip_prefix("sha2 ") {
            Some(v) => v.to_string(),
            None => lock
                .split("[[package]]")
                .find(|p| p.contains("name = \"sha2\""))
                .and_then(|p| p.lines().find_map(|l| l.strip_prefix("version = ")))
                .unwrap()
                .trim_matches('"')
                .to_string(),
        };
        let tag = String::from_utf8(STATE_TAG.to_vec()).unwrap();
        assert!(
            tag.ends_with(&format!(" sha2-{version}:")),
            "{tag} vs {version}"
        );
    }

    /// A saved hash state under another tag isn't used: the file is read from its start, and
    /// its verdict is right.
    #[tokio::test] // spec: OPS-109
    async fn a_hash_state_of_another_format_reads_the_file_again() {
        let fx = fx();
        let file = pattern(2 * BLOCK, 4);
        let ws = workspace(&[("a", "v1.0.0/f.bin", &file)]);
        let t = target(&ws, Vec::new());
        let pass = fx.pass(Arc::new(SystemProbe));
        let r = pass
            .step(&t, Start::Begin, bytes(BLOCK as u64), never())
            .await
            .unwrap();
        assert_eq!(r.checked_bytes, BLOCK as u64, "{r:?}");
        let scope = t.scope.clone();
        fx.states
            .suite_db()
            .call(move |conn| {
                let state: Vec<u8> = conn
                    .query_row(
                        "SELECT hash_state FROM integrity_partial WHERE scope = ?1",
                        params![scope],
                        |r| r.get(0),
                    )
                    .map_err(|e| sql(&e))?;
                let other = [
                    b"lil-integrity-v0 sha2-0.0.0:".as_slice(),
                    &state[STATE_TAG.len()..],
                ]
                .concat();
                conn.execute(
                    "UPDATE integrity_partial SET hash_state = ?2 WHERE scope = ?1",
                    params![scope, other],
                )
                .map_err(|e| sql(&e))
            })
            .await
            .unwrap();
        let r = pass
            .step(&t, Start::Continue, Timing::default(), never())
            .await
            .unwrap();
        assert!(r.cycle_done, "{r:?}");
        assert_eq!(r.checked_bytes, file.len() as u64, "read from its start");
        assert_eq!(r.found, [], "it matches");
        fx.states.close();
    }

    /// Two looks at one path in one step make one finding, and the step saves.
    #[tokio::test] // spec: OPS-109
    async fn two_looks_at_one_path_in_a_step_make_one_finding() {
        let fx = fx();
        let ws = workspace(&[("a", "v1.0.0/1.png", b"1")]);
        let db = ws.root.parent().unwrap().join("broken.db");
        broken_db(&db);
        let twice = || Database {
            path: WORKSPACE_DB_PATH.into(),
            file: db.clone(),
        };
        let t = target(&ws, vec![twice(), twice()]);
        let pass = fx.pass(Arc::new(SystemProbe));
        let r = run_cycle(&pass, &t, Start::Begin).await;
        assert!(r.cycle_done, "{r:?}");
        assert_eq!(r.found, [Kind::Database]);
        fx.states.close();
    }

    /// The status gives each database's last whole check, by its role; a database not checked
    /// whole for the overdue age is overdue, one never checked counting from when the pass
    /// first knew it, and a check that is stopped partway doesn't count.
    #[tokio::test] // spec: OPS-109
    async fn each_database_says_when_it_was_last_checked_whole() {
        let fx = fx();
        let ws = workspace(&[("a", "v1.0.0/1.png", b"1")]);
        let good = ws.root.parent().unwrap().join("good.db");
        rusqlite::Connection::open(&good)
            .unwrap()
            .execute_batch("CREATE TABLE t (a);")
            .unwrap();
        let t = target(
            &ws,
            vec![Database {
                path: SUITE_DB_PATH.into(),
                file: good,
            }],
        );
        let pass = fx.pass(Arc::new(SystemProbe));
        let age = Duration::from_secs(3600);
        let status = || async {
            pass.status(&t.scope, std::slice::from_ref(&t.scope), false, age)
                .await
                .unwrap()
                .databases
        };
        // Stopped before its database: known, never checked, not overdue yet.
        let asked = Arc::new(AtomicUsize::new(0));
        let stop: Stop = {
            let asked = asked.clone();
            Arc::new(move || asked.fetch_add(1, Ordering::SeqCst) >= 4)
        };
        let r = pass
            .step(&t, Start::Begin, Timing::default(), stop)
            .await
            .unwrap();
        assert!(r.stopped && !r.cycle_done, "{r:?}");
        let before = status().await;
        assert_eq!(
            before,
            [DatabaseCheck {
                role: "suite state".into(),
                last_checked: None,
                overdue: false,
            }]
        );
        fx.clock.advance(age);
        assert!(!status().await[0].overdue, "overdue only past the age");
        fx.clock.advance(Duration::from_secs(1));
        assert!(
            status().await[0].overdue,
            "never checked for more than the age"
        );
        let checked_at = lil_schema::time::rfc3339(pass.now_secs());
        let r = pass
            .step(&t, Start::Continue, Timing::default(), never())
            .await
            .unwrap();
        assert!(r.cycle_done, "{r:?}");
        let after = status().await;
        assert_eq!(after[0].last_checked.as_deref(), Some(checked_at.as_str()));
        assert!(!after[0].overdue);
        fx.clock.advance(age + Duration::from_secs(1));
        assert!(status().await[0].overdue, "the age passed since its check");
        fx.states.close();
    }

    /// A `stop` that is true while a database is checked interrupts it: the query ends with
    /// SQLite's interrupted result, not by finishing, and the check says it was stopped.
    #[test] // spec: OPS-109
    fn a_stop_during_a_database_check_interrupts_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("small.db");
        rusqlite::Connection::open(&file)
            .unwrap()
            .execute_batch(
                "CREATE TABLE t (a INTEGER, b BLOB);
                 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 20000)
                 INSERT INTO t SELECT i, randomblob(32) FROM n;
                 CREATE INDEX t_b ON t (b);",
            )
            .unwrap();
        let fp = FailPoints::none();
        assert_eq!(check_database(&file, &fp, &|| false), DbCheck::Ok);
        assert_eq!(
            check_database(&file, &fp, &|| true),
            DbCheck::Stopped { interrupted: true }
        );
    }

    /// A step looks at no more files than its cap.
    #[tokio::test] // spec: OPS-109
    async fn a_step_looks_at_no_more_files_than_its_cap() {
        let fx = fx();
        let ws = workspace(&[
            ("a", "v1.0.0/1.png", b"1"),
            ("a", "v1.0.0/2.png", b"2"),
            ("a", "v1.0.0/3.png", b"3"),
            ("a", "v1.0.0/4.png", b"4"),
            ("a", "v1.0.0/5.png", b"5"),
        ]);
        let t = target(&ws, Vec::new());
        let pass = fx.pass(Arc::new(SystemProbe));
        let two = Timing {
            step_files: 2,
            ..Timing::default()
        };
        let mut start = Start::Begin;
        let mut each = Vec::new();
        loop {
            let r = pass.step(&t, start, two, never()).await.unwrap();
            start = Start::Continue;
            each.push(r.checked_files);
            if r.cycle_done {
                break;
            }
        }
        assert_eq!(each, [2, 2, 1]);
        fx.states.close();
    }

    /// The status lists at most 100 findings, oldest first, with the total and `findings_cut`.
    #[tokio::test] // spec: OPS-109
    async fn the_status_is_cut_at_a_hundred_with_the_total() {
        let fx = fx();
        let files: Vec<(String, Vec<u8>)> = (0..105)
            .map(|i| (format!("v1.0.0/{i:03}.png"), vec![1u8]))
            .collect();
        let list: Vec<(&str, &str, &[u8])> = files
            .iter()
            .map(|(p, b)| ("a", p.as_str(), b.as_slice()))
            .collect();
        let ws = workspace(&list);
        for (p, _) in &files {
            remove(
                &ws.root
                    .join("projects/p/assets/a")
                    .join(relative(p).unwrap()),
            );
        }
        let t = target(&ws, Vec::new());
        let pass = fx.pass(Arc::new(SystemProbe));
        assert_eq!(run_cycle(&pass, &t, Start::Begin).await.found.len(), 105);
        let status = pass
            .status(&t.scope, std::slice::from_ref(&t.scope), true, DB_OVERDUE)
            .await
            .unwrap();
        assert_eq!(status.findings.len(), 100);
        assert_eq!(status.findings_total, 105);
        assert_eq!(status.findings_cut, Some(true));
        let shown = serde_json::to_value(&status).unwrap();
        assert_eq!(shown["findings_cut"], true);
        let fewer = pass
            .status("other", &["other".to_string()], true, DB_OVERDUE)
            .await
            .unwrap();
        assert_eq!(
            serde_json::to_value(&fewer).unwrap(),
            json!({"last_full": null, "cursor_percent": 0, "skipped": 0, "skipped_manifests": 0,
                   "findings": [],
                   "findings_total": 0, "databases": []})
        );
        fx.states.close();
    }

    /// The idle time: counted calls and `busy` start it again, a `ui:*` read in flight holds a
    /// step off without starting it again, and every call's start moves the count a step
    /// yields to.
    #[test] // spec: OPS-109
    fn the_idle_time_counts_from_the_last_thing_that_held_the_pass_off() {
        let clock = lil_testkit::FakeClock::new();
        let busy = Arc::new(AtomicBool::new(false));
        let activity = {
            let busy = busy.clone();
            Activity::new(clock.clone(), Arc::new(move || busy.load(Ordering::SeqCst)))
        };
        assert_eq!(activity.idle_for(), Some(Duration::ZERO));
        clock.advance(Duration::from_secs(200));
        activity.call_started(false);
        assert_eq!(activity.idle_for(), None, "a call in flight");
        activity.call_ended(false);
        assert_eq!(
            activity.idle_for(),
            Some(Duration::from_secs(200)),
            "an app's read"
        );
        let calls = activity.calls();
        activity.call_started(true);
        assert_ne!(activity.calls(), calls);
        clock.advance(Duration::from_secs(10));
        activity.call_ended(true);
        assert_eq!(activity.idle_for(), Some(Duration::ZERO));
        clock.advance(IDLE_AFTER);
        busy.store(true, Ordering::SeqCst);
        assert_eq!(activity.idle_for(), None, "a job or a backup");
        busy.store(false, Ordering::SeqCst);
        assert_eq!(activity.idle_for(), Some(Duration::ZERO));
        clock.advance(IDLE_AFTER);
        assert_eq!(activity.idle_for(), Some(IDLE_AFTER));
    }

    #[test] // spec: OPS-109
    fn a_sealed_files_ref_is_its_version_folders() {
        let m = "projects/p/assets/chr_a/chr_a.manifest.json";
        assert_eq!(
            sealed_ref("0123456789abcdef", m, "v1.2.3/x.png").as_deref(),
            Some("lil://0123456789abcdef/p/chr_a@1.2.3")
        );
        assert_eq!(sealed_ref("0123456789abcdef", m, "x.png"), None);
        assert_eq!(sealed_ref("0123456789abcdef", m, "va/x.png"), None);
    }
}
