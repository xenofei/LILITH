//! Backup destinations (Appendix L "Destination record"): their records in `suite.toml`, and
//! what the core learns about each from its runs, in the suite `state.db`.
//!
//! **The record** ([`Record`]) is the table `[backup.destinations.<id>]` of `suite.toml`, where
//! `<id>` is `dst_` and 8 random lowercase hex characters ([`new_id`]). The core writes it with
//! targeted edits that keep every other key, comment and the order
//! ([`crate::store::set_backup_destination`]). The local part reads only the kind `drive`: any
//! other entry is left untouched in the file and listed nowhere ([`load`]). One of the kind `b2`
//! is reserved for the off-site part; every other one, whose kind or another field is missing or
//! isn't valid, is a drive's damaged entry, of which only the id is known ([`read_all`]) and what is
//! recorded of its backups ([`last_backup`]).
//! No secret is ever in a record: the repository password is the secret store's entry named
//! by the destination's id ([`super::secret::entry`]).
//!
//! **What runs learn** ([`Learned`]) is the suite `state.db` table `backup_destinations` (suite
//! migration 15), by destination id: when the drive was last seen, when its last backup was
//! saved, the last run ([`LastRun`]), the repository's size, and the monthly check's state
//! (when the last passing check ended, whether the newest one failed and its message, which
//! twelfth of the packs it read). Never in `suite.toml`.
//!
//! **A sheet nobody saw yet** ([`Unseen`]) is the suite `state.db` table
//! `backup_unseen_sheets` (suite migrations 16 and 17): a new drive whose add made the
//! password, from before its record is saved until the app that asked acknowledged its
//! recovery sheet (`backup/sheet_shown`), or the add is undone. A row a stopped core left is checked at
//! the next start: kept when its repository holds a backup or another destination names it,
//! else undone; one flagged `removed` (its destination removed since) is only dropped.

use std::path::Path;

use lil_platform::Env;
use rusqlite::{OptionalExtension as _, params};
use serde::{Deserialize, Serialize};

use super::drive::{BACKUPS_FOLDER, DriveRecord};
use super::secret::is_destination_id;
use crate::state::{StateDb, StateError};
use crate::store::{FailPoints, StoreError};

/// The kind of a drive destination.
pub const KIND_DRIVE: &str = "drive";

/// The kind reserved for the off-site part (Appendix L).
const KIND_B2: &str = "b2";

/// The longest label, in characters (Appendix L).
pub const LABEL_MAX_CHARS: usize = 64;

/// The refusal of a destination id that no destination here has (Appendix L).
pub const NO_SUCH_DRIVE: &str = "No backup drive here has that id.";

/// The label of a drive whose volume has none, when none is given (Appendix L).
pub const DEFAULT_LABEL: &str = "Backup drive";

/// A drive destination's record (Appendix L "Destination record").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// `dst_` and 8 lowercase hex characters.
    pub id: String,
    /// Your name for it: 1 to 64 characters with no control character.
    pub label: String,
    /// When it was added, RFC 3339 in UTC.
    pub created: String,
    /// restic's repository id.
    pub repo_id: String,
    /// The drive's volume GUID, `{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}`.
    pub volume_guid: String,
    /// The `id` its marker file holds.
    pub marker: String,
    /// The repository folder, relative to the volume's root: `LILITH-Backups\<repo_id>`.
    pub path: String,
}

impl Record {
    /// What finds the drive ([`super::drive::find`]).
    pub fn drive(&self) -> DriveRecord {
        DriveRecord {
            volume_guid: self.volume_guid.clone(),
            marker: self.marker.clone(),
            repo_id: self.repo_id.clone(),
            path: self.path.clone(),
        }
    }

    /// The record's fields as `suite.toml` holds them, in the appendix's order.
    fn fields(&self) -> [(&'static str, &str); 7] {
        [
            ("kind", KIND_DRIVE),
            ("label", &self.label),
            ("created", &self.created),
            ("repo_id", &self.repo_id),
            ("volume_guid", &self.volume_guid),
            ("marker", &self.marker),
            ("path", &self.path),
        ]
    }

    /// The record of the table `id` with `fields`, when it is a valid drive record.
    fn from_fields(id: &str, fields: &[(String, String)]) -> Option<Record> {
        let get = |key: &str| {
            fields
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
        };
        let record = Record {
            id: id.to_string(),
            label: get("label")?,
            created: get("created")?,
            repo_id: get("repo_id")?,
            volume_guid: get("volume_guid")?,
            marker: get("marker")?,
            path: get("path")?,
        };
        let valid = get("kind").as_deref() == Some(KIND_DRIVE)
            && is_destination_id(&record.id)
            && is_destination_id(&record.marker)
            && valid_label(&record.label)
            && !record.repo_id.is_empty()
            && is_volume_guid(&record.volume_guid)
            && valid_path(&record.path);
        valid.then_some(record)
    }
}

/// Whether `label` can be a destination's label: 1 to [`LABEL_MAX_CHARS`] characters, none of
/// them a control character.
pub fn valid_label(label: &str) -> bool {
    let n = label.chars().count();
    (1..=LABEL_MAX_CHARS).contains(&n) && !label.chars().any(char::is_control)
}

/// Whether `guid` is a volume GUID as a record holds it: `{8-4-4-4-12}` hex digits in braces.
pub fn is_volume_guid(guid: &str) -> bool {
    let Some(inner) = guid.strip_prefix('{').and_then(|g| g.strip_suffix('}')) else {
        return false;
    };
    let parts: Vec<&str> = inner.split('-').collect();
    parts.len() == 5
        && parts
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(p, n)| p.len() == n && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Whether `path` is a repository folder a record can hold: `LILITH-Backups\<name>`, plain
/// relative parts only.
fn valid_path(path: &str) -> bool {
    let mut parts = Path::new(path).components();
    let first = parts.next();
    let second = parts.next();
    matches!(
        (first, second, parts.next()),
        (
            Some(std::path::Component::Normal(a)),
            Some(std::path::Component::Normal(_)),
            None
        ) if a.eq_ignore_ascii_case(BACKUPS_FOLDER)
    )
}

/// The repository folder of a new repository: `LILITH-Backups\<repo_id>` (Appendix L).
pub fn repository_path(repo_id: &str) -> String {
    format!("{BACKUPS_FOLDER}\\{repo_id}")
}

/// A new destination id, `dst_` and 8 random lowercase hex characters, that none of `taken`
/// has, nor any of `marked` (the ids of new drives' marks, [`Unseen`]: a mark's undo would
/// otherwise touch the new destination's entry).
///
/// # Panics
/// When the operating system's random generator fails.
pub fn new_id(taken: &[Record], marked: &[String]) -> String {
    new_id_from(taken, marked, || {
        let mut bytes = [0u8; 4];
        lil_platform::ids::random_bytes(&mut bytes)
            .expect("the operating system random generator failed");
        bytes
    })
}

/// [`new_id`], its random bytes from `next`.
fn new_id_from(taken: &[Record], marked: &[String], mut next: impl FnMut() -> [u8; 4]) -> String {
    loop {
        let id = format!(
            "dst_{}",
            next()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        );
        if !taken.iter().any(|r| r.id == id) && !marked.contains(&id) {
            return id;
        }
    }
}

fn unreadable(why: impl std::fmt::Display) -> StoreError {
    StoreError::Io {
        path: "suite.toml".to_string(),
        why: format!("its backup destinations can't be read ({why})"),
    }
}

/// Why `suite.toml`'s backup drives can't be read ([`read_all`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unreadable {
    /// The file can't be read.
    File(std::io::ErrorKind),
    /// The part that lists the backup drives is damaged: near `line` when the TOML parse error
    /// points at one.
    Damaged(Option<usize>),
}

impl Unreadable {
    /// What `lil doctor` says of it after "backups: " (Appendix L): only what is damaged and
    /// where, never the parse error's own words, which name the TOML's keys and may quote the
    /// file.
    pub fn words(&self) -> String {
        match self {
            Unreadable::File(_) => "suite.toml can't be read".to_string(),
            Unreadable::Damaged(Some(line)) => {
                format!("the list of backup drives in suite.toml is damaged near line {line}")
            }
            Unreadable::Damaged(None) => {
                "the list of backup drives in suite.toml is damaged".to_string()
            }
        }
    }
}

/// The drive destinations of `env`'s `suite.toml`, in the file's order (module docs). No file
/// is no destination.
///
/// # Errors
/// `store.io` when the file can't be read, isn't UTF-8 or TOML, or `backup` or
/// `backup.destinations` isn't a table.
pub fn load(env: &Env) -> Result<Vec<Record>, StoreError> {
    load_all(env).map(|(records, _)| records)
}

/// As [`load`], with what [`read_all`] left out.
///
/// # Errors
/// As [`load`].
pub fn load_all(env: &Env) -> Result<(Vec<Record>, Vec<String>), StoreError> {
    read_all(env).map_err(|why| match why {
        Unreadable::File(kind) => unreadable(kind),
        Unreadable::Damaged(_) => unreadable("the part that lists the backup drives is damaged"),
    })
}

/// The records of [`load`], with the ids of the drives' damaged entries, which are left out
/// (module docs).
///
/// # Errors
/// Why the drives can't be read, for `lil doctor`: the file can't be, or the part that lists them
/// is damaged.
pub fn read_all(env: &Env) -> Result<(Vec<Record>, Vec<String>), Unreadable> {
    let text = match env.read_suite_toml() {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Default::default()),
        Err(e) => return Err(Unreadable::File(e.kind())),
    };
    // The parse error names the TOML's own keys and may quote the file (a path, a label): only
    // its line goes to the log, and the words say only what is damaged and where.
    let tables = lil_schema::suite_edit::backup_destinations(&text).map_err(|e| {
        tracing::warn!(line = ?e.line, "suite.toml's backup destinations can't be read");
        Unreadable::Damaged(e.line)
    })?;
    let (mut records, mut left_out) = (Vec::new(), Vec::new());
    for (id, fields) in &tables {
        match Record::from_fields(id, fields) {
            Some(record) => records.push(record),
            None if fields.iter().any(|(k, v)| k == "kind" && v == KIND_B2) => {}
            None => left_out.push(id.clone()),
        }
    }
    Ok((records, left_out))
}

/// The drive destination `id`, if `suite.toml` holds it ([`load`]).
///
/// # Errors
/// As [`load`].
pub fn find(env: &Env, id: &str) -> Result<Option<Record>, StoreError> {
    Ok(load(env)?.into_iter().find(|r| r.id == id))
}

/// Writes `record` to its table, adding it or setting every field of an existing one.
///
/// # Errors
/// `params.invalid`-like [`StoreError::Invalid`] for a record that isn't valid; otherwise the
/// `suite.toml` write's errors.
pub async fn save(env: &Env, record: &Record, fp: &FailPoints) -> Result<(), StoreError> {
    let fields: Vec<(String, String)> = record
        .fields()
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    if Record::from_fields(&record.id, &fields).is_none() {
        return Err(StoreError::Invalid(
            "a backup destination record needs an id, a label of 1 to 64 characters, a volume \
             GUID, a marker id, a repository id and a LILITH-Backups path"
                .to_string(),
        ));
    }
    crate::store::set_backup_destination(env, &record.id, &record.fields(), fp).await?;
    Ok(())
}

/// Adds `record`, whose id no destination has yet.
///
/// # Errors
/// [`StoreError::Invalid`] when a destination already has its id; otherwise as [`save`].
pub async fn add(env: &Env, record: &Record, fp: &FailPoints) -> Result<(), StoreError> {
    if find(env, &record.id)?.is_some() {
        return Err(StoreError::Invalid(format!(
            "the backup destination {} exists already",
            record.id
        )));
    }
    save(env, record, fp).await
}

/// Forgets the destination `id`: its table leaves `suite.toml`. Returns whether it was there.
/// Its repository, backups and marker file stay where they are.
///
/// # Errors
/// The `suite.toml` write's errors.
pub async fn remove(env: &Env, id: &str, fp: &FailPoints) -> Result<bool, StoreError> {
    crate::store::remove_backup_destination(env, id, fp).await
}

// ---------------------------------------------------------------------------------------------
// What runs learn (the suite `state.db`).
// ---------------------------------------------------------------------------------------------

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RunOutcome {
    Ok,
    Partial,
    Failed,
}

/// The step that failed, though a backup was kept (Appendix L "The stage folder and the two
/// phases", "Retention and the monthly check"): the second pass (the first pass's backup is
/// kept), or a step after the backup. A run records only the first that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    #[serde(rename = "second pass")]
    SecondPass,
    Retention,
    Prune,
    Check,
}

/// At most this many of a partial run's unread files are kept (Appendix L `ITEMS_LISTED`).
pub const ITEMS_LISTED: usize = 100;

/// The newest run of a destination (Appendix L `backup.status`'s `last_run`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastRun {
    /// When it ended, RFC 3339 in UTC.
    pub at: String,
    pub outcome: RunOutcome,
    /// The run's failure when it failed; otherwise the failed step's; otherwise, for a partial
    /// run, `backup.partial`; `None` for an ok run with no failed step.
    pub code: Option<String>,
    /// The same error's message.
    pub message: Option<String>,
    /// restic's own text for a `backup.tool` failure, path-free and scrubbed, when it gave any
    /// (Appendix L "restic's exit codes"): shown collapsed under the message, never in a line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub failed_step: Option<Step>,
    /// How many files restic couldn't read.
    pub partial_count: u64,
    /// The first [`ITEMS_LISTED`] of them, as token paths.
    pub files_unread: Vec<String>,
    /// It didn't find the drive, and the drive was merely away ([`super::drive::away`]) when that
    /// was recorded, with no fault from before waiting for a run that succeeds: the status forgives
    /// it once another drive has a later backup. Never in an answer; `false` in a record from before
    /// it.
    #[serde(default)]
    pub away: bool,
}

/// What the core has learned about one destination (module docs). Times are Unix seconds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Learned {
    pub last_seen: Option<i64>,
    pub last_ok: Option<i64>,
    pub last_run: Option<LastRun>,
    pub size_bytes: Option<u64>,
    /// When the last check that passed ended.
    pub check_ok: Option<i64>,
    /// The newest check failed.
    pub check_failed: bool,
    /// The twelfth of the packs the last passing check read: 1 to 12, 0 before any.
    pub check_round: u32,
    /// The failed check's message, while [`Learned::check_failed`]: kept apart from
    /// [`LastRun`], whose step an earlier failed step of a later run takes (Appendix L: the
    /// warning about a failed check stays until a check passes).
    pub check_message: Option<String>,
}

pub(super) fn sql(e: &rusqlite::Error) -> StateError {
    match e.sqlite_error_code() {
        Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase) => {
            StateError::Corrupt(e.to_string())
        }
        _ => StateError::Io(e.to_string()),
    }
}

/// What the suite database `db` holds about the destination `id` (nothing learned yet: the
/// default).
///
/// # Errors
/// The database's errors.
pub async fn learned(db: &StateDb, id: &str) -> Result<Learned, StateError> {
    let id = id.to_string();
    db.call(move |conn| {
        conn.query_row(
            "SELECT last_seen_utc, last_ok_utc, last_run, size_bytes, check_ok_utc, check_failed,
                    check_round, check_message
             FROM backup_destinations WHERE id = ?1",
            params![id],
            |r| {
                let last_run: Option<String> = r.get(2)?;
                let size: Option<i64> = r.get(3)?;
                let round: i64 = r.get(6)?;
                Ok(Learned {
                    last_seen: r.get(0)?,
                    last_ok: r.get(1)?,
                    // A row this build can't read is no last run, not a failure of the call.
                    last_run: last_run.and_then(|t| serde_json::from_str(&t).ok()),
                    size_bytes: size.and_then(|s| u64::try_from(s).ok()),
                    check_ok: r.get(4)?,
                    check_failed: r.get::<_, i64>(5)? != 0,
                    check_round: u32::try_from(round).unwrap_or(0),
                    check_message: r.get(7)?,
                })
            },
        )
        .optional()
        .map(Option::unwrap_or_default)
        .map_err(|e| sql(&e))
    })
    .await
}

/// Runs `update` (one SQL statement over `?1` the id and `?2` a value) on the destination's
/// row, made first when it isn't there.
async fn update(
    db: &StateDb,
    id: &str,
    statement: &'static str,
    value: rusqlite::types::Value,
) -> Result<(), StateError> {
    let id = id.to_string();
    db.call(move |conn| {
        let tx = conn.transaction().map_err(|e| sql(&e))?;
        tx.execute(
            "INSERT INTO backup_destinations (id) VALUES (?1) ON CONFLICT(id) DO NOTHING",
            params![id],
        )
        .map_err(|e| sql(&e))?;
        tx.execute(statement, params![id, value])
            .map_err(|e| sql(&e))?;
        tx.commit().map_err(|e| sql(&e))
    })
    .await
}

/// Records that the drive of `id` was found at `utc`.
///
/// # Errors
/// The database's errors.
pub async fn set_seen(db: &StateDb, id: &str, utc: i64) -> Result<(), StateError> {
    update(
        db,
        id,
        "UPDATE backup_destinations SET last_seen_utc = ?2 WHERE id = ?1",
        utc.into(),
    )
    .await
}

/// Records `run`, of the workspace `workspace`, as the newest run of `id`, and with `saved_at`
/// when its backup was saved (`last_ok`, and that workspace's newest backup to `id`), in one
/// transaction.
///
/// # Errors
/// The database's errors.
pub async fn set_run(
    db: &StateDb,
    id: &str,
    workspace: &str,
    run: &LastRun,
    saved_at: Option<i64>,
) -> Result<(), StateError> {
    let json = serde_json::to_string(run).expect("a run record serialises");
    let id = id.to_string();
    let workspace = workspace.to_string();
    db.call(move |conn| {
        let tx = conn.transaction().map_err(|e| sql(&e))?;
        tx.execute(
            "INSERT INTO backup_destinations (id) VALUES (?1) ON CONFLICT(id) DO NOTHING",
            params![id],
        )
        .map_err(|e| sql(&e))?;
        tx.execute(
            "UPDATE backup_destinations SET last_run = ?2,
                 last_ok_utc = COALESCE(?3, last_ok_utc)
             WHERE id = ?1",
            params![id, json, saved_at],
        )
        .map_err(|e| sql(&e))?;
        if let Some(at) = saved_at {
            tx.execute(
                "INSERT INTO backup_workspaces (id, workspace, last_ok_utc) VALUES (?1, ?2, ?3)
                 ON CONFLICT(id, workspace) DO UPDATE
                 SET last_ok_utc = MAX(last_ok_utc, excluded.last_ok_utc)",
                params![id, workspace, at],
            )
            .map_err(|e| sql(&e))?;
        }
        tx.commit().map_err(|e| sql(&e))
    })
    .await
}

/// When the newest backup of the workspace `workspace` to `id` was saved; `None` before any.
///
/// # Errors
/// The database's errors.
pub async fn workspace_ok(
    db: &StateDb,
    id: &str,
    workspace: &str,
) -> Result<Option<i64>, StateError> {
    let (id, workspace) = (id.to_string(), workspace.to_string());
    db.call(move |conn| {
        conn.query_row(
            "SELECT last_ok_utc FROM backup_workspaces WHERE id = ?1 AND workspace = ?2",
            params![id, workspace],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| sql(&e))
    })
    .await
}

/// The last backup to some drives, as far as is known. The greater one is the one to tell, so of
/// several drives' it is the maximum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LastBackup {
    /// None is recorded.
    None,
    /// None is recorded, but a damaged entry's id isn't a destination's either, so what is recorded
    /// of that drive can't be found.
    NotKnown,
    /// When it was saved.
    At(i64),
}

/// The last backup of `workspace` (with none, of any) to one of the destinations `ids`. The status
/// line and `lil doctor` both count the drives' damaged entries ([`read_all`]) this way.
///
/// # Errors
/// What is recorded of one of them can't be read, as any destination's.
pub async fn last_backup(
    db: &StateDb,
    ids: &[String],
    workspace: Option<&str>,
) -> Result<LastBackup, StateError> {
    let mut last = LastBackup::None;
    for id in ids {
        let learned = learned(db, id).await?;
        let ok = match workspace {
            Some(workspace) => workspace_ok(db, id, workspace).await?,
            None => learned.last_ok,
        };
        last = last.max(match ok {
            Some(at) => LastBackup::At(at),
            None if is_destination_id(id) => LastBackup::None,
            None => LastBackup::NotKnown,
        });
    }
    Ok(last)
}

/// Records the repository's size.
///
/// # Errors
/// The database's errors.
pub async fn set_size(db: &StateDb, id: &str, bytes: u64) -> Result<(), StateError> {
    update(
        db,
        id,
        "UPDATE backup_destinations SET size_bytes = ?2 WHERE id = ?1",
        i64::try_from(bytes).unwrap_or(i64::MAX).into(),
    )
    .await
}

/// Records a check that passed at `utc` having read the twelfth `round`.
///
/// # Errors
/// The database's errors.
pub async fn set_check_passed(
    db: &StateDb,
    id: &str,
    utc: i64,
    round: u32,
) -> Result<(), StateError> {
    let id = id.to_string();
    db.call(move |conn| {
        let tx = conn.transaction().map_err(|e| sql(&e))?;
        tx.execute(
            "INSERT INTO backup_destinations (id) VALUES (?1) ON CONFLICT(id) DO NOTHING",
            params![id],
        )
        .map_err(|e| sql(&e))?;
        tx.execute(
            "UPDATE backup_destinations SET check_ok_utc = ?2, check_failed = 0, check_round = ?3,
                 check_message = NULL
             WHERE id = ?1",
            params![id, utc, round],
        )
        .map_err(|e| sql(&e))?;
        tx.commit().map_err(|e| sql(&e))
    })
    .await
}

/// Records that the newest check failed with `message`: it is due again at the next run.
///
/// # Errors
/// The database's errors.
pub async fn set_check_failed(db: &StateDb, id: &str, message: &str) -> Result<(), StateError> {
    update(
        db,
        id,
        "UPDATE backup_destinations SET check_failed = 1, check_message = ?2 WHERE id = ?1",
        message.to_string().into(),
    )
    .await
}

/// A new drive whose add made the password and whose recovery sheet nobody is known to have
/// seen yet (module docs): what undoing that add at a later start needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unseen {
    pub id: String,
    pub volume_guid: String,
    pub repo_id: String,
    /// `LILITH-Backups` was there before the add.
    pub existed: bool,
    /// The add's session workspace id, `none` without one: where its idempotency row is.
    pub workspace: String,
    pub scope: String,
    pub key: String,
    /// The add's idempotency key was released.
    pub key_released: bool,
    /// The drive is done with: `backup.destination_remove` removed the destination, or the add
    /// was undone. Its drive is never touched again, and its mark goes once the add's key is
    /// released too (till then the key is pending: [`set_key_released`]).
    pub removed: bool,
}

/// Records `unseen`, made at `utc` (a row for its id already there is replaced; `removed` is
/// never set here: [`flag_removed`]).
///
/// # Errors
/// The database's errors.
pub async fn mark_unseen(db: &StateDb, unseen: &Unseen, utc: i64) -> Result<(), StateError> {
    let u = unseen.clone();
    db.call(move |conn| {
        conn.execute(
            "INSERT OR REPLACE INTO backup_unseen_sheets
                 (id, volume_guid, repo_id, existed, workspace, scope, key, key_released,
                  marked_utc)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                u.id,
                u.volume_guid,
                u.repo_id,
                i64::from(u.existed),
                u.workspace,
                u.scope,
                u.key,
                i64::from(u.key_released),
                utc
            ],
        )
        .map(drop)
        .map_err(|e| sql(&e))
    })
    .await
}

/// Every new drive whose recovery sheet nobody is known to have seen, oldest first.
///
/// # Errors
/// The database's errors.
pub async fn unseen(db: &StateDb) -> Result<Vec<Unseen>, StateError> {
    db.call(move |conn| {
        let mut statement = conn
            .prepare(
                "SELECT id, volume_guid, repo_id, existed, workspace, scope, key, key_released,
                        removed
                 FROM backup_unseen_sheets ORDER BY marked_utc, id",
            )
            .map_err(|e| sql(&e))?;
        let rows = statement
            .query_map([], |r| {
                Ok(Unseen {
                    id: r.get(0)?,
                    volume_guid: r.get(1)?,
                    repo_id: r.get(2)?,
                    existed: r.get::<_, i64>(3)? != 0,
                    workspace: r.get(4)?,
                    scope: r.get(5)?,
                    key: r.get(6)?,
                    key_released: r.get::<_, i64>(7)? != 0,
                    removed: r.get::<_, i64>(8)? != 0,
                })
            })
            .map_err(|e| sql(&e))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| sql(&e))
    })
    .await
}

/// Records that the add of `id`'s idempotency key was released: a mark whose drive is done
/// with (`removed`) goes, any other is kept for its drive's check. One call on the database's
/// thread, so it and [`drive_undone`] never miss each other.
///
/// # Errors
/// The database's errors.
pub async fn set_key_released(db: &StateDb, id: &str) -> Result<(), StateError> {
    let id = id.to_string();
    db.call(move |conn| {
        conn.execute(
            "DELETE FROM backup_unseen_sheets WHERE id = ?1 AND removed = 1",
            params![id],
        )
        .and_then(|_| {
            conn.execute(
                "UPDATE backup_unseen_sheets SET key_released = 1 WHERE id = ?1",
                params![id],
            )
        })
        .map(drop)
        .map_err(|e| sql(&e))
    })
    .await
}

/// Records that the add of `id` is undone on its drive: its mark goes when its key is
/// released, else it stays, flagged as removed, with the key pending till its workspace's next
/// read-write open releases it ([`set_key_released`]).
///
/// # Errors
/// The database's errors.
pub async fn drive_undone(db: &StateDb, id: &str) -> Result<(), StateError> {
    let id = id.to_string();
    db.call(move |conn| {
        conn.execute(
            "DELETE FROM backup_unseen_sheets WHERE id = ?1 AND key_released = 1",
            params![id],
        )
        .and_then(|_| {
            conn.execute(
                "UPDATE backup_unseen_sheets SET removed = 1 WHERE id = ?1",
                params![id],
            )
        })
        .map(drop)
        .map_err(|e| sql(&e))
    })
    .await
}

/// Flags the mark of `id`, if there is one, as removed (`backup.destination_remove`): a later
/// start then only clears it.
///
/// # Errors
/// The database's errors.
pub async fn flag_removed(db: &StateDb, id: &str) -> Result<(), StateError> {
    let id = id.to_string();
    db.call(move |conn| {
        conn.execute(
            "UPDATE backup_unseen_sheets SET removed = 1 WHERE id = ?1",
            params![id],
        )
        .map(drop)
        .map_err(|e| sql(&e))
    })
    .await
}

/// Forgets the mark of `id`: its sheet was acknowledged by the app that asked, or its add is
/// undone.
///
/// # Errors
/// The database's errors.
pub async fn clear_unseen(db: &StateDb, id: &str) -> Result<(), StateError> {
    let id = id.to_string();
    db.call(move |conn| {
        conn.execute(
            "DELETE FROM backup_unseen_sheets WHERE id = ?1",
            params![id],
        )
        .map(drop)
        .map_err(|e| sql(&e))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> Record {
        Record {
            id: "dst_0a1b2c3d".into(),
            label: "Blue drive".into(),
            created: "2026-12-19T10:00:00Z".into(),
            repo_id: "5f1e".into(),
            volume_guid: "{aaaaaaaa-0000-0000-0000-000000000001}".into(),
            marker: "dst_0a1b2c3d".into(),
            path: r"LILITH-Backups\5f1e".into(),
        }
    }

    fn fields(r: &Record) -> Vec<(String, String)> {
        r.fields()
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test] // spec: OPS-051
    fn a_valid_record_reads_back_and_an_invalid_one_is_left_out() {
        let r = record();
        assert_eq!(Record::from_fields(&r.id, &fields(&r)), Some(r.clone()));
        let broken: [fn(&mut Record); 7] = [
            |r| r.id = "dst_XYZ".into(),
            |r| r.label = String::new(),
            |r| r.label = "x".repeat(65),
            |r| r.label = "a\nb".into(),
            |r| r.volume_guid = "E:".into(),
            |r| r.path = r"..\elsewhere".into(),
            |r| r.marker = "someone".into(),
        ];
        for (i, f) in broken.iter().enumerate() {
            let mut bad = record();
            f(&mut bad);
            assert_eq!(Record::from_fields(&bad.id, &fields(&bad)), None, "row {i}");
        }
        let mut b2 = fields(&r);
        b2[0].1 = KIND_B2.into();
        assert_eq!(Record::from_fields(&r.id, &b2), None, "only drives");
        assert!(valid_label(&"é".repeat(64)));
    }

    /// An id a new drive's mark holds is never given again, nor a record's: the same random
    /// bytes again are skipped till new ones come.
    #[test] // spec: OPS-051
    fn a_new_id_is_never_a_marks_or_a_records() {
        let taken = vec![record()];
        let marked = vec!["dst_0a0b0c0d".to_string()];
        let mut draws = [
            [0x0a, 0x0b, 0x0c, 0x0d],
            [0x0a, 0x0b, 0x0c, 0x0d],
            [0x01, 0x02, 0x03, 0x04],
        ]
        .into_iter();
        let id = new_id_from(&taken, &marked, || draws.next().unwrap());
        assert_eq!(id, "dst_01020304");
        let mut again = [[0x0a, 0x0b, 0x0c, 0x0d], [0x0e, 0x0f, 0x10, 0x11]].into_iter();
        assert_eq!(
            new_id_from(&[], &[], || again.next().unwrap()),
            "dst_0a0b0c0d",
            "free when nothing holds it"
        );
        let held = taken[0].id.strip_prefix("dst_").unwrap();
        let bytes: Vec<u8> = (0..4)
            .map(|i| u8::from_str_radix(&held[2 * i..2 * i + 2], 16).unwrap())
            .collect();
        let mut draws = [bytes.try_into().unwrap(), [0x01, 0x02, 0x03, 0x04]].into_iter();
        assert_eq!(
            new_id_from(&taken, &marked, || draws.next().unwrap()),
            "dst_01020304"
        );
    }

    #[test] // spec: OPS-051
    fn new_ids_are_destination_ids_none_has() {
        let taken = vec![record()];
        for _ in 0..50 {
            let id = new_id(&taken, &[]);
            assert!(is_destination_id(&id), "{id}");
            assert_ne!(id, taken[0].id);
        }
        assert_eq!(repository_path("ab12"), r"LILITH-Backups\ab12");
        assert!(valid_path(&repository_path("ab12")));
        assert!(!valid_path("LILITH-Backups"));
        assert!(!valid_path(r"C:\LILITH-Backups\x"));
    }

    #[test] // spec: OPS-084
    fn a_last_run_has_appendix_l_fields() {
        let run = LastRun {
            at: "2026-12-19T10:00:00Z".into(),
            outcome: RunOutcome::Partial,
            code: Some("backup.partial".into()),
            message: Some("Partial backup: 1 file could not be read".into()),
            detail: None,
            failed_step: None,
            partial_count: 1,
            files_unread: vec!["<workspace>/a.txt".into()],
            away: false,
        };
        assert_eq!(
            serde_json::to_value(&run).unwrap(),
            serde_json::json!({
                "at": "2026-12-19T10:00:00Z", "outcome": "partial", "code": "backup.partial",
                "message": "Partial backup: 1 file could not be read", "failed_step": null,
                "partial_count": 1, "files_unread": ["<workspace>/a.txt"], "away": false
            })
        );
        // One from before `away`: a failure like any other.
        let old = serde_json::json!({
            "at": "2026-12-19T10:00:00Z", "outcome": "failed",
            "code": "backup.destination_missing", "message": null, "failed_step": null,
            "partial_count": 0, "files_unread": []
        });
        assert!(!serde_json::from_value::<LastRun>(old).unwrap().away);
        for (step, name) in [
            (Step::SecondPass, "second pass"),
            (Step::Retention, "retention"),
            (Step::Prune, "prune"),
            (Step::Check, "check"),
        ] {
            assert_eq!(serde_json::to_value(step).unwrap(), name);
            assert_eq!(serde_json::from_value::<Step>(name.into()).unwrap(), step);
        }
    }

    /// `add`, `save`, `load` and `remove` through `suite.toml`: records come back in the file's
    /// order, a record of another kind and a broken one stay in the file and are listed
    /// nowhere, an id already there can't be added again, and removing one keeps the rest.
    #[tokio::test] // spec: OPS-051, CORE-007
    async fn records_live_in_suite_toml() {
        let env = lil_testkit::TestEnv::new();
        let fp = FailPoints::none();
        assert!(
            load(&env.env).unwrap().is_empty(),
            "no file, no destination"
        );
        env.suite_toml_set(
            "[backup.destinations.dst_bbbbbbbb]\nkind = 'b2'\nlabel = 'Cloud'\n\
             [backup.destinations.dst_cccccccc]\nkind = 'drive'\nlabel = 'Broken'\n",
        );
        let a = record();
        let mut b = record();
        b.id = new_id(std::slice::from_ref(&a), &[]);
        b.label = "Red".into();
        add(&env.env, &a, &fp).await.unwrap();
        add(&env.env, &b, &fp).await.unwrap();
        assert_eq!(load(&env.env).unwrap(), [a.clone(), b.clone()]);
        assert!(matches!(
            add(&env.env, &a, &fp).await,
            Err(StoreError::Invalid(_))
        ));
        let mut relabelled = a.clone();
        relabelled.label = "Green".into();
        save(&env.env, &relabelled, &fp).await.unwrap();
        assert_eq!(find(&env.env, &a.id).unwrap(), Some(relabelled));
        let mut bad = b.clone();
        bad.label = String::new();
        assert!(save(&env.env, &bad, &fp).await.is_err());
        assert!(remove(&env.env, &a.id, &fp).await.unwrap());
        assert!(!remove(&env.env, &a.id, &fp).await.unwrap());
        assert_eq!(load(&env.env).unwrap(), [b]);
        let text = std::fs::read_to_string(env.env.suite_toml()).unwrap();
        assert!(
            text.contains("dst_bbbbbbbb") && text.contains("dst_cccccccc"),
            "{text}"
        );
    }

    /// What runs learn round-trips through the suite database, one row per destination.
    #[tokio::test] // spec: OPS-080, OPS-084
    async fn what_runs_learn_is_kept_by_destination() {
        let env = lil_testkit::TestEnv::new();
        let states =
            crate::state::StateRegistry::open(&env.env, std::sync::Arc::new(|_: &str| {})).unwrap();
        let db = states.suite();
        let id = "dst_0a1b2c3d";
        assert_eq!(learned(db, id).await.unwrap(), Learned::default());
        set_seen(db, id, 10).await.unwrap();
        let run = LastRun {
            at: "2026-12-19T10:00:00Z".into(),
            outcome: RunOutcome::Ok,
            code: None,
            message: None,
            detail: None,
            failed_step: None,
            partial_count: 0,
            files_unread: Vec::new(),
            away: false,
        };
        set_run(db, id, "0123456789abcdef", &run, Some(20))
            .await
            .unwrap();
        let failed = LastRun {
            outcome: RunOutcome::Failed,
            code: Some("backup.tool".into()),
            ..run.clone()
        };
        set_run(db, id, "0123456789abcdef", &failed, None)
            .await
            .unwrap();
        set_size(db, id, 4096).await.unwrap();
        set_check_passed(db, id, 30, 3).await.unwrap();
        set_check_failed(db, id, "Some backup data on Blue is damaged.")
            .await
            .unwrap();
        let got = learned(db, id).await.unwrap();
        assert_eq!(
            got,
            Learned {
                last_seen: Some(10),
                last_ok: Some(20),
                last_run: Some(failed),
                size_bytes: Some(4096),
                check_ok: Some(30),
                check_failed: true,
                check_round: 3,
                check_message: Some("Some backup data on Blue is damaged.".into()),
            }
        );
        // Each workspace's newest backup to it, another workspace's its own; an older save
        // never moves it back.
        set_run(db, id, "fedcba9876543210", &run, Some(15))
            .await
            .unwrap();
        assert_eq!(
            workspace_ok(db, id, "0123456789abcdef").await.unwrap(),
            Some(20)
        );
        assert_eq!(
            workspace_ok(db, id, "fedcba9876543210").await.unwrap(),
            Some(15)
        );
        set_run(db, id, "fedcba9876543210", &run, Some(12))
            .await
            .unwrap();
        assert_eq!(
            workspace_ok(db, id, "fedcba9876543210").await.unwrap(),
            Some(15)
        );
        assert_eq!(
            workspace_ok(db, id, "aaaaaaaaaaaaaaaa").await.unwrap(),
            None
        );
        // A check that passes clears the failure and its message.
        set_check_passed(db, id, 40, 4).await.unwrap();
        let got = learned(db, id).await.unwrap();
        assert!(!got.check_failed && got.check_message.is_none(), "{got:?}");
        assert_eq!(
            learned(db, "dst_ffffffff").await.unwrap(),
            Learned::default()
        );
        states.close();
    }
}
