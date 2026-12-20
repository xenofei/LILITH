//! The idle-time integrity pass (OPS-109; Appendix L "The integrity pass"): it re-hashes the
//! files of every sealed version against their manifests and runs `PRAGMA quick_check` on the
//! state databases, in small resumable steps, and reports what doesn't match. It reads; it never
//! changes, moves or repairs anything.
//!
//! **Scopes and cycles.** Each open workspace is a scope (its id): a cycle of it checks its
//! sealed files, manifest by manifest in path order and each manifest's files in path order, then
//! its `state.db`. The suite's own `state.db` is the scope [`SUITE_SCOPE`], with a cycle of its
//! own. What a scope's cycle has done ([`Cycle`]: the cursor, the databases done, the counts) and
//! its findings are kept in the suite `state.db` (suite migration 18), so a restart continues
//! where it stopped.
//!
//! **A step** ([`Pass::step`]) checks from the cursor until it has read [`STEP_BYTES`] (a file or
//! database larger than that is checked alone, in a step of its own), then saves the cursor, the
//! findings and the counts in one transaction. Its reads run on a blocking thread, through the
//! core's [`Probe`], and a database is checked through a read-only connection of its own, so no
//! call ever waits for a step. `stop` is asked before each file and each block of [`BLOCK`]
//! bytes, and while a database is checked: once it says so the step ends, the file it was
//! reading unchecked (the next step reads it again).
//!
//! **What a check finds** ([`Kind`]): a sealed file that isn't there is `missing`; one whose
//! SHA-256 (an LFS pointer's `oid`) isn't its manifest's is `damaged` when it is empty or all
//! zeros (CORE-034's marks, told by the file itself) and `changed` otherwise; a database whose
//! `quick_check` fails, or that can't be read as a database, is `database`. A file that is
//! online-only in a synced folder (a cloud placeholder, [`FileIdentity::is_cloud_placeholder`])
//! is never opened, so never downloaded: it is counted as skipped, and its finding, if it has
//! one, stays.
//!
//! **Findings** are raised once: a later cycle that finds one again keeps it as it is (its
//! `found_at` too), a check that finds the file or database matching again drops it, and a
//! cycle's end drops the ones it didn't find again (their version is gone). [`Pass::step`]
//! returns the new ones, for the caller's one `integrity_mismatch` event each.
//!
//! **When steps run** is the caller's: [`Activity`] tells how long the core has been idle for
//! the pass (no job, backup or counted call), and whether a call has started since a step began.
//!
//! No path is ever in a log line here: paths go only into the findings, which the tools give to
//! `ui:*` and `cli` callers alone (Appendix L "Paths").

use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use lil_platform::Clock;
use lil_platform::fs::Probe;
use rusqlite::{OptionalExtension as _, params};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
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

/// How much of a file is read between two looks at `stop`.
pub const BLOCK: usize = 1024 * 1024;

/// How long nothing may have held the pass off before a step runs (OPS-109).
pub const IDLE_AFTER: Duration = Duration::from_secs(5 * 60);

/// How long after a cycle ended the next one starts (OPS-109).
pub const CYCLE_EVERY: Duration = Duration::from_secs(30 * 24 * 3600);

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
    /// How long after a cycle ended the next one starts.
    pub cycle_every: Duration,
    /// How often the core looks whether a step may run.
    pub poll: Duration,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing {
            idle_after: IDLE_AFTER,
            step_bytes: STEP_BYTES,
            cycle_every: CYCLE_EVERY,
            poll: POLL,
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
    /// At most [`FINDINGS_LISTED`], oldest first.
    pub findings: Vec<Finding>,
    /// Every finding of the scopes.
    pub findings_total: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub findings_cut: Option<bool>,
}

/// A scope's cycle, as the suite `state.db` keeps it (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cycle {
    /// How many cycles the scope has started (0: none yet).
    pub cycle: i64,
    /// A cycle is under way.
    pub running: bool,
    /// The last file checked: its manifest's workspace-relative path and its path in the asset
    /// folder.
    pub cursor: Option<(String, String)>,
    /// The databases of the cycle checked so far.
    pub databases_done: u32,
    /// The online-only files the cycle under way skipped.
    pub skipped: u64,
    /// Those the last cycle that ended skipped.
    pub last_skipped: u64,
    pub percent: u8,
    /// When the last cycle ended, Unix seconds.
    pub last_full: Option<i64>,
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
    /// Go on with the cycle under way, or start one (`integrity.run`).
    Begin,
    /// Start a cycle from the start, even one under way (`integrity.run {full: true}`).
    Restart,
}

/// What one step did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// No cycle was under way or due: the step did nothing.
    pub idle: bool,
    pub checked_files: u64,
    pub checked_bytes: u64,
    /// The new findings, for one event each.
    pub found: Vec<Kind>,
    /// The online-only files it skipped.
    pub skipped: u64,
    /// The cycle ended in this step.
    pub cycle_done: bool,
    /// `stop` ended it before its budget or its cycle did.
    pub stopped: bool,
}

/// What a step's walk learned about one path.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Seen {
    /// It matches: a finding of it goes.
    Matches,
    /// It doesn't: a finding of it is made, or kept.
    Mismatch(Kind),
    /// It wasn't read (online-only): a finding of it stays.
    Kept,
}

/// One path the walk looked at, by its finding's path.
#[derive(Debug, Clone)]
struct Look {
    path: String,
    r#ref: Option<String>,
    seen: Seen,
}

/// What a step's walk did, for its one transaction.
#[derive(Debug, Default)]
struct Walked {
    looks: Vec<Look>,
    /// Folders whose findings stay: an online-only manifest's asset folder.
    kept_under: Vec<String>,
    cursor: Option<(String, String)>,
    databases_done: u32,
    files: u64,
    bytes: u64,
    skipped: u64,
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
            Start::Restart => true,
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

    /// One step of `target`'s cycle (module docs): at most `budget` bytes read, unless one file
    /// or database is larger, ended early once `stop` says so.
    ///
    /// # Errors
    /// The database's errors; nothing is saved then, and the next step checks the same files.
    pub async fn step(
        &self,
        target: &Target,
        start: Start,
        budget: u64,
        stop: Stop,
    ) -> Result<Report, StateError> {
        let mut cycle = self.cycle(&target.scope).await?;
        if self.starts(&cycle, start) {
            cycle = Cycle {
                cycle: cycle.cycle + 1,
                running: true,
                cursor: None,
                databases_done: 0,
                skipped: 0,
                last_skipped: cycle.last_skipped,
                percent: 0,
                last_full: cycle.last_full,
            };
        } else if !cycle.running {
            return Ok(Report {
                idle: true,
                ..Report::default()
            });
        }
        let walked = {
            let (target, from) = (target.clone(), cycle.clone());
            let (probe, fp) = (self.probe.clone(), self.fp.clone());
            tokio::task::spawn_blocking(move || walk(&target, &from, budget, &*probe, &fp, &*stop))
                .await
                .map_err(|e| StateError::Io(format!("an integrity step's thread failed: {e}")))?
        };
        let now = self.now_secs();
        let scope = target.scope.clone();
        let report = Report {
            idle: false,
            checked_files: walked.files,
            checked_bytes: walked.bytes,
            found: Vec::new(),
            skipped: walked.skipped,
            cycle_done: walked.done,
            stopped: walked.stopped,
        };
        let found = self
            .db
            .call(move |conn| save(conn, &scope, &cycle, &walked, now))
            .await?;
        tracing::info!(
            files = report.checked_files,
            bytes = report.checked_bytes,
            found = found.len(),
            skipped = report.skipped,
            cycle_done = report.cycle_done,
            stopped = report.stopped,
            "an integrity step"
        );
        Ok(Report { found, ..report })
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
    ) -> Result<Status, StateError> {
        let (scope, scopes) = (scope.to_string(), scopes.to_vec());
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
                let total = u64::try_from(total).unwrap_or(0);
                let skipped = if cycle.running && cycle.last_full.is_none() {
                    cycle.skipped
                } else {
                    cycle.last_skipped
                };
                Ok(Status {
                    last_full: cycle.last_full.map(lil_schema::time::rfc3339),
                    cursor_percent: cycle.percent,
                    skipped,
                    findings_cut: (total > findings.len() as u64).then_some(true),
                    findings,
                    findings_total: total,
                })
            })
            .await
    }
}

/// The kept cycle of `scope` (the default before its first).
fn read_cycle(conn: &rusqlite::Connection, scope: &str) -> Result<Cycle, StateError> {
    conn.query_row(
        "SELECT cycle, running, cursor_manifest, cursor_file, databases_done, skipped,
                last_skipped, percent, last_full_utc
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
                skipped: u64::try_from(r.get::<_, i64>(5)?).unwrap_or(0),
                last_skipped: u64::try_from(r.get::<_, i64>(6)?).unwrap_or(0),
                percent: u8::try_from(r.get::<_, i64>(7)?).unwrap_or(0),
                last_full: r.get(8)?,
            })
        },
    )
    .optional()
    .map(Option::unwrap_or_default)
    .map_err(|e| sql(&e))
}

/// Saves what a step of `scope` walked, in one transaction: each path's finding made, kept or
/// dropped, the cycle's cursor and counts, and at the cycle's end the findings it didn't find
/// again dropped. Returns the new findings' kinds.
fn save(
    conn: &mut rusqlite::Connection,
    scope: &str,
    from: &Cycle,
    walked: &Walked,
    now: i64,
) -> Result<Vec<Kind>, StateError> {
    let tx = conn.transaction().map_err(|e| sql(&e))?;
    let mut found = Vec::new();
    for look in &walked.looks {
        match &look.seen {
            Seen::Matches => {
                tx.execute(
                    "DELETE FROM integrity_findings WHERE scope = ?1 AND path = ?2",
                    params![scope, look.path],
                )
                .map_err(|e| sql(&e))?;
            }
            Seen::Kept => {
                tx.execute(
                    "UPDATE integrity_findings SET cycle = ?3 WHERE scope = ?1 AND path = ?2",
                    params![scope, look.path, from.cycle],
                )
                .map_err(|e| sql(&e))?;
            }
            Seen::Mismatch(kind) => {
                let made = tx
                    .execute(
                        "INSERT INTO integrity_findings (scope, path, kind, ref, found_utc, cycle)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                         ON CONFLICT(scope, path) DO NOTHING",
                        params![scope, look.path, kind.as_str(), look.r#ref, now, from.cycle],
                    )
                    .map_err(|e| sql(&e))?;
                if made == 1 {
                    found.push(*kind);
                } else {
                    tx.execute(
                        "UPDATE integrity_findings SET kind = ?3, ref = ?4, cycle = ?5
                         WHERE scope = ?1 AND path = ?2",
                        params![scope, look.path, kind.as_str(), look.r#ref, from.cycle],
                    )
                    .map_err(|e| sql(&e))?;
                }
            }
        }
    }
    for folder in &walked.kept_under {
        tx.execute(
            "UPDATE integrity_findings SET cycle = ?3
             WHERE scope = ?1 AND substr(path, 1, length(?2) + 1) = ?2 || '/'",
            params![scope, folder, from.cycle],
        )
        .map_err(|e| sql(&e))?;
    }
    let skipped = from.skipped + walked.skipped;
    let (cursor_manifest, cursor_file) = walked.cursor.clone().unzip();
    if walked.done {
        tx.execute(
            "DELETE FROM integrity_findings WHERE scope = ?1 AND cycle < ?2",
            params![scope, from.cycle],
        )
        .map_err(|e| sql(&e))?;
    }
    tx.execute(
        "INSERT INTO integrity_cycles (scope, cycle, running, cursor_manifest, cursor_file,
                 databases_done, skipped, last_skipped, percent, last_full_utc)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(scope) DO UPDATE SET cycle = ?2, running = ?3, cursor_manifest = ?4,
             cursor_file = ?5, databases_done = ?6, skipped = ?7, last_skipped = ?8,
             percent = ?9, last_full_utc = ?10",
        params![
            scope,
            from.cycle,
            i64::from(!walked.done),
            cursor_manifest,
            cursor_file,
            i64::from(walked.databases_done),
            i64::try_from(skipped).unwrap_or(i64::MAX),
            i64::try_from(if walked.done {
                skipped
            } else {
                from.last_skipped
            })
            .unwrap_or(i64::MAX),
            i64::from(if walked.done { 100 } else { walked.percent }),
            if walked.done {
                Some(now)
            } else {
                from.last_full
            },
        ],
    )
    .map_err(|e| sql(&e))?;
    tx.commit().map_err(|e| sql(&e))?;
    Ok(found)
}

/// The step's reads (module docs), on a blocking thread: from `from`'s cursor until `budget` is
/// read, the cycle's files and databases are all checked, or `stop` says so.
fn walk(
    target: &Target,
    from: &Cycle,
    budget: u64,
    probe: &dyn Probe,
    fp: &FailPoints,
    stop: &(dyn Fn() -> bool + Send + Sync),
) -> Walked {
    let mut w = Walked {
        cursor: from.cursor.clone(),
        databases_done: from.databases_done,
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
    // Whether `size` more bytes still fit the step: the first file or database always does.
    let fits = |w: &Walked, size: u64| {
        w.files == 0 && w.databases_done == from.databases_done
            || w.bytes.saturating_add(size) <= budget
    };
    if let Some(files) = &target.files
        && from.databases_done == 0
    {
        for (i, manifest) in manifests.iter().enumerate() {
            let after = match &w.cursor {
                Some((m, f)) if m == manifest => Some(f.clone()),
                Some((m, _)) if m > manifest => continue,
                _ => None,
            };
            w.percent = share(i);
            if stop() {
                w.stopped = true;
                return w;
            }
            let Some(folder) = asset_folder(manifest) else {
                continue;
            };
            let Some(hashes) = sealed_files(probe, &files.root, manifest, folder, &mut w) else {
                continue;
            };
            for (inner, want) in hashes {
                if after.as_ref().is_some_and(|a| inner <= *a) {
                    continue;
                }
                let path = joined(folder, &inner);
                let Ok(rel) = relative(&path) else {
                    continue;
                };
                let abs = files.root.join(rel);
                let size = probe.identity(&abs).map_or(0, |id| id.size);
                if !fits(&w, size) {
                    return w;
                }
                if stop() {
                    w.stopped = true;
                    return w;
                }
                let seen = match check_file(probe, &abs, &want, fp, stop) {
                    Checked::Stopped => {
                        w.stopped = true;
                        return w;
                    }
                    Checked::Unread => None,
                    Checked::Skipped => {
                        w.skipped += 1;
                        Some(Seen::Kept)
                    }
                    Checked::Missing => Some(Seen::Mismatch(Kind::Missing)),
                    Checked::Read { bytes, seen } => {
                        w.bytes += bytes;
                        Some(seen)
                    }
                };
                w.files += 1;
                if let Some(seen) = seen {
                    w.looks.push(Look {
                        r#ref: sealed_ref(&files.workspace_id, manifest, &inner),
                        path,
                        seen,
                    });
                }
                w.cursor = Some((manifest.clone(), inner));
            }
        }
    }
    let files_units = manifests.len();
    while (w.databases_done as usize) < target.databases.len() {
        let db = &target.databases[w.databases_done as usize];
        w.percent = share(files_units + w.databases_done as usize);
        let size = probe.identity(&db.file).map_or(0, |id| id.size);
        if !fits(&w, size) {
            return w;
        }
        if stop() {
            w.stopped = true;
            return w;
        }
        match quick_check(&db.file, stop) {
            DbCheck::Stopped => {
                w.stopped = true;
                return w;
            }
            DbCheck::Unread => {}
            DbCheck::Ok => w.looks.push(Look {
                path: db.path.clone(),
                r#ref: None,
                seen: Seen::Matches,
            }),
            DbCheck::Failed => w.looks.push(Look {
                path: db.path.clone(),
                r#ref: None,
                seen: Seen::Mismatch(Kind::Database),
            }),
        }
        w.bytes += size;
        w.databases_done += 1;
    }
    w.done = true;
    w.percent = 100;
    w
}

/// The sealed files of the manifest at `manifest` (workspace-relative; its asset folder
/// `folder`), by their path in the asset folder, in path order: `None` when the manifest can't
/// be read (gone, or not one) and when it is online-only, whose files' findings then stay.
fn sealed_files(
    probe: &dyn Probe,
    root: &Path,
    manifest: &str,
    folder: &str,
    w: &mut Walked,
) -> Option<Vec<(String, String)>> {
    let abs = root.join(relative(manifest).ok()?);
    let id = probe.identity(&abs).ok()?;
    if id.is_cloud_placeholder() {
        w.skipped += 1;
        w.kept_under.push(folder.to_string());
        return None;
    }
    let mut text = String::new();
    probe.open_read(&abs).ok()?.read_to_string(&mut text).ok()?;
    let (parsed, _) = lil_schema::Manifest::parse(&text).ok()?;
    Some(parsed.view().hashes.into_iter().collect())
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
#[derive(Debug, PartialEq, Eq)]
enum Checked {
    /// It isn't there.
    Missing,
    /// It is online-only: never opened.
    Skipped,
    /// It couldn't be read (locked, or denied): neither a finding nor a match.
    Unread,
    /// `stop` ended the read.
    Stopped,
    Read {
        bytes: u64,
        seen: Seen,
    },
}

/// Reads the file at `abs` against the SHA-256 `want` (bare hex): an LFS pointer by its `oid`,
/// else its bytes, [`BLOCK`] at a time with `stop` asked before each (module docs).
fn check_file(
    probe: &dyn Probe,
    abs: &Path,
    want: &str,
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
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; BLOCK];
    let (mut bytes, mut zeros, mut first) = (0u64, true, true);
    let mut head: Vec<u8> = Vec::new();
    loop {
        if stop() {
            return Checked::Stopped;
        }
        let n = match file.read(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Checked::Unread,
        };
        if n == 0 {
            break;
        }
        let block = &buf[..n];
        hasher.update(block);
        zeros &= block.iter().all(|&b| b == 0);
        if head.len() < crate::store::write::LFS_POINTER_MAX {
            head.extend_from_slice(block);
        }
        bytes += n as u64;
        if first {
            first = false;
            hold(fp);
        }
    }
    let got = if bytes < crate::store::write::LFS_POINTER_MAX as u64 {
        crate::store::lfs_pointer_oid(&head)
    } else {
        None
    }
    .unwrap_or_else(|| hex(&hasher.finalize()));
    let seen = if got.eq_ignore_ascii_case(want) {
        Seen::Matches
    } else if zeros {
        Seen::Mismatch(Kind::Damaged)
    } else {
        Seen::Mismatch(Kind::Changed)
    };
    Checked::Read { bytes, seen }
}

/// A test may hold a step here, mid-hash: it waits while `integrity.mid_hash` errs, for at most
/// [`HOLD_AT_MOST`].
fn hold(fp: &FailPoints) {
    let until = std::time::Instant::now() + HOLD_AT_MOST;
    while fp.hit("integrity.mid_hash").is_err() && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What `PRAGMA quick_check` found.
#[derive(Debug, PartialEq, Eq)]
enum DbCheck {
    Ok,
    /// It failed, or the file isn't a database.
    Failed,
    /// It couldn't be opened or read (busy, missing): not checked.
    Unread,
    /// `stop` interrupted it.
    Stopped,
}

/// `PRAGMA quick_check` on `file` through a read-only connection of its own, interrupted once
/// `stop` says so.
fn quick_check(file: &Path, stop: &(dyn Fn() -> bool + Send + Sync)) -> DbCheck {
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
    let interrupt = conn.get_interrupt_handle();
    let finished = std::sync::atomic::AtomicBool::new(false);
    let stopped = std::sync::atomic::AtomicBool::new(false);
    let result = std::thread::scope(|s| {
        s.spawn(|| {
            while !finished.load(Ordering::SeqCst) {
                if stop() {
                    stopped.store(true, Ordering::SeqCst);
                    interrupt.interrupt();
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        let result = conn.prepare("PRAGMA quick_check").and_then(|mut stmt| {
            stmt.query_map([], |r| r.get::<_, String>(0))
                .and_then(|rows| rows.collect::<rusqlite::Result<Vec<String>>>())
        });
        finished.store(true, Ordering::SeqCst);
        result
    });
    if stopped.load(Ordering::SeqCst) {
        return DbCheck::Stopped;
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
    use std::sync::atomic::AtomicBool;

    use lil_platform::fs::{FileIdentity, SystemProbe, VolumeInfo};
    use serde_json::json;

    use super::*;

    /// A probe that says the files named are online-only and panics when one is opened.
    #[derive(Debug)]
    struct Cloud {
        placeholders: Vec<PathBuf>,
        opened: Mutex<Vec<PathBuf>>,
    }

    impl Probe for Cloud {
        fn identity(&self, path: &Path) -> io::Result<FileIdentity> {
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

    /// Removes a file of the test's own folder.
    #[allow(clippy::disallowed_methods)]
    fn remove(path: &Path) {
        std::fs::remove_file(path).unwrap();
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

    async fn run_cycle(pass: &Pass, target: &Target, start: Start) -> Report {
        let mut total = Report::default();
        let mut start = start;
        loop {
            let r = pass.step(target, start, STEP_BYTES, never()).await.unwrap();
            start = Start::Continue;
            total.checked_files += r.checked_files;
            total.found.extend(r.found);
            total.skipped += r.skipped;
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
            .status(&t.scope, std::slice::from_ref(&t.scope), true)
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
            .status(&t.scope, std::slice::from_ref(&t.scope), false)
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
            .status(&t.scope, std::slice::from_ref(&t.scope), true)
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
        let first = Arc::new(Cloud {
            placeholders: Vec::new(),
            opened: Mutex::new(Vec::new()),
        });
        {
            let states =
                crate::state::StateRegistry::open(&env.env, Arc::new(|_: &str| {})).unwrap();
            let pass = Pass::new(states.suite_db(), first.clone(), fp.clone(), clock.clone());
            let r = pass.step(&t, Start::Begin, 150, never()).await.unwrap();
            assert_eq!((r.checked_files, r.cycle_done), (1, false), "{r:?}");
            let r = pass
                .step(&t, Start::IfDue { every: CYCLE_EVERY }, 150, never())
                .await
                .unwrap();
            assert_eq!((r.checked_files, r.cycle_done), (1, false), "{r:?}");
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
        let second = Arc::new(Cloud {
            placeholders: Vec::new(),
            opened: Mutex::new(Vec::new()),
        });
        let states = crate::state::StateRegistry::open(&env.env, Arc::new(|_: &str| {})).unwrap();
        let pass = Pass::new(states.suite_db(), second.clone(), fp, clock.clone());
        let status = pass
            .status(&t.scope, std::slice::from_ref(&t.scope), true)
            .await
            .unwrap();
        assert_eq!((status.cursor_percent, status.last_full), (50, None));
        let r = pass
            .step(&t, Start::Continue, STEP_BYTES, never())
            .await
            .unwrap();
        assert!(r.cycle_done && r.checked_files == 2, "{r:?}");
        assert_eq!(read(&second), ["3.png", "4.png"]);
        // Ended, the cycle isn't due again for 30 days; then it is.
        let idle = pass
            .step(&t, Start::IfDue { every: CYCLE_EVERY }, STEP_BYTES, never())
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
            opened: Mutex::new(Vec::new()),
        });
        let pass = fx.pass(probe.clone());
        let r = run_cycle(&pass, &t, Start::Begin).await;
        assert_eq!((r.skipped, r.found.len()), (1, 0), "{r:?}");
        assert!(!probe.opened.lock().unwrap().contains(&cloud));
        let status = pass
            .status(&t.scope, std::slice::from_ref(&t.scope), true)
            .await
            .unwrap();
        assert_eq!(
            (status.skipped, status.findings_total),
            (1, 1),
            "{status:?}"
        );
        fx.states.close();
    }

    /// `stop` ends a step between two blocks of a file: the file is read again by the next
    /// step, and the cursor stays before it.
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
        let r = pass.step(&t, Start::Begin, STEP_BYTES, stop).await.unwrap();
        assert!(r.stopped && !r.cycle_done, "{r:?}");
        assert_eq!(r.checked_files, 1);
        let cycle = pass.cycle(&t.scope).await.unwrap();
        assert_eq!(
            cycle.cursor,
            Some((ws.manifests[0].clone(), "v1.0.0/1.png".into()))
        );
        let r = pass
            .step(&t, Start::Continue, STEP_BYTES, never())
            .await
            .unwrap();
        assert!(r.cycle_done && r.checked_files == 1, "{r:?}");
        assert_eq!(r.checked_bytes, big.len() as u64);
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
            .status(&t.scope, std::slice::from_ref(&t.scope), true)
            .await
            .unwrap();
        assert_eq!(status.findings.len(), 100);
        assert_eq!(status.findings_total, 105);
        assert_eq!(status.findings_cut, Some(true));
        let shown = serde_json::to_value(&status).unwrap();
        assert_eq!(shown["findings_cut"], true);
        let fewer = pass
            .status("other", &["other".to_string()], true)
            .await
            .unwrap();
        assert_eq!(
            serde_json::to_value(&fewer).unwrap(),
            json!({"last_full": null, "cursor_percent": 0, "skipped": 0, "findings": [],
                   "findings_total": 0})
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
