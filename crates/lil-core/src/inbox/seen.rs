//! The workspace `state.db` table `inbox_seen` (P4b-R35; workspace migration 10): the
//! output-relative paths the inbox has seen, each with the size, last write and file id it had,
//! so "new" means not in it, or another file under a seen name ([`SeenRow::is_new`]).
//!
//! Two kinds of row have a key that is never an output-relative path (a path never starts with
//! `:`): the seed's marker, `:seeded:<folder>` ([`seeded_key`]), which names the folder the rows
//! were seeded from (its `lil_platform::paths::folder_key`), and a taking row, `:taking:<path>`
//! ([`taking_key`]), written with the file's size, last write and file id before its entry's
//! `inbox.json` and removed in the same transaction as the path's own row ([`upsert`]). A
//! taking row left by a crash between the two says which file that entry was taken from.
//!
//! The rows are of one folder: a watch that starts on a folder the marker doesn't name seeds
//! it afresh ([`reseed`]): every row goes, the folder's files are seen and the marker names it,
//! in one transaction.

use std::collections::HashMap;

use lil_platform::FileIdentity;
use lil_platform::output_watch::OutputFile;
use rusqlite::params;

use crate::state::{StateDb, StateError};

/// The prefix of the seed marker's key (module docs): never an output-relative path (a path
/// never starts with `:`).
const SEEDED: &str = ":seeded:";
/// The prefix of a taking row's key (module docs).
const TAKING: &str = ":taking:";

/// The key of the seed marker of the folder whose `folder_key` is `folder`.
pub(super) fn seeded_key(folder: &str) -> String {
    format!("{SEEDED}{folder}")
}

/// The key of the taking row of the output-relative path `key`.
pub(super) fn taking_key(key: &str) -> String {
    format!("{TAKING}{key}")
}

/// FILETIME units (100 ns) per millisecond, and the milliseconds from 1601 to 1970.
const TICKS_PER_MS: i64 = 10_000;
const EPOCH_GAP_MS: i64 = 11_644_473_600_000;

fn sql(e: &rusqlite::Error) -> StateError {
    match e.sqlite_error_code() {
        Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase) => {
            StateError::Corrupt(e.to_string())
        }
        _ => StateError::Io(e.to_string()),
    }
}

/// A last write (FILETIME) as the table keeps it: Unix milliseconds.
fn mtime_ms(last_write: i64) -> i64 {
    last_write / TICKS_PER_MS - EPOCH_GAP_MS
}

/// One `inbox_seen` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SeenRow {
    pub key: String,
    pub size: i64,
    /// The last write, Unix milliseconds.
    pub mtime: i64,
    pub file_id: Option<Vec<u8>>,
}

impl SeenRow {
    pub(super) fn of(file: &OutputFile) -> SeenRow {
        SeenRow {
            key: file.rel.clone(),
            size: i64::try_from(file.identity.size).unwrap_or(i64::MAX),
            mtime: mtime_ms(file.identity.last_write),
            file_id: file.identity.file_id.map(|id| id.to_vec()),
        }
    }

    /// The taking row of `file` (module docs): its identity under [`taking_key`].
    pub(super) fn taking(file: &OutputFile) -> SeenRow {
        SeenRow {
            key: taking_key(&file.rel),
            ..SeenRow::of(file)
        }
    }

    /// The seed marker row of the folder whose `folder_key` is `folder`.
    pub(super) fn seeded(folder: &str) -> SeenRow {
        SeenRow {
            key: seeded_key(folder),
            size: 0,
            mtime: 0,
            file_id: None,
        }
    }

    /// Whether the size or last write in `identity` differs from the row's: only then is a
    /// seen file opened again for its file id.
    pub(super) fn differs(&self, identity: &FileIdentity) -> bool {
        self.size != i64::try_from(identity.size).unwrap_or(i64::MAX)
            || self.mtime != mtime_ms(identity.last_write)
    }

    /// Whether the opened file `identity` is another file than the row's under the same key:
    /// another file id, or, when either has none, another size or last write.
    pub(super) fn is_new(&self, identity: &FileIdentity) -> bool {
        match (&self.file_id, identity.file_id) {
            (Some(row), Some(now)) => row.as_slice() != now.as_slice(),
            _ => self.differs(identity),
        }
    }
}

/// Every row of the table, by key.
pub(super) async fn load(state: &StateDb) -> Result<HashMap<String, SeenRow>, StateError> {
    state
        .call(|conn| {
            let mut stmt = conn
                .prepare("SELECT key, size, mtime, file_id FROM inbox_seen")
                .map_err(|e| sql(&e))?;
            stmt.query_map([], |r| {
                Ok(SeenRow {
                    key: r.get(0)?,
                    size: r.get(1)?,
                    mtime: r.get(2)?,
                    file_id: r.get(3)?,
                })
            })
            .and_then(|rows| {
                rows.map(|row| row.map(|row| (row.key.clone(), row)))
                    .collect::<rusqlite::Result<HashMap<_, _>>>()
            })
            .map_err(|e| sql(&e))
        })
        .await
}

/// Writes `rows` in one transaction; a key already there takes the new row's size, last write
/// and file id. The taking row of each output-relative path written goes in the same
/// transaction.
pub(super) async fn upsert(state: &StateDb, rows: Vec<SeenRow>) -> Result<(), StateError> {
    if rows.is_empty() {
        return Ok(());
    }
    state
        .call(move |conn| {
            let tx = conn.transaction().map_err(|e| sql(&e))?;
            {
                let mut stmt = tx
                    .prepare(
                        "INSERT INTO inbox_seen (key, size, mtime, file_id)
                         VALUES (?1, ?2, ?3, ?4)
                         ON CONFLICT (key) DO UPDATE SET
                             size = excluded.size,
                             mtime = excluded.mtime,
                             file_id = excluded.file_id",
                    )
                    .map_err(|e| sql(&e))?;
                let mut taken = tx
                    .prepare("DELETE FROM inbox_seen WHERE key = ?1")
                    .map_err(|e| sql(&e))?;
                for row in &rows {
                    stmt.execute(params![row.key, row.size, row.mtime, row.file_id])
                        .map_err(|e| sql(&e))?;
                    if !row.key.starts_with(':') {
                        taken
                            .execute(params![taking_key(&row.key)])
                            .map_err(|e| sql(&e))?;
                    }
                }
            }
            tx.commit().map_err(|e| sql(&e))
        })
        .await
}

/// Replaces every row of the table with `rows` (a seed, module docs), in one transaction.
pub(super) async fn reseed(state: &StateDb, rows: Vec<SeenRow>) -> Result<(), StateError> {
    state
        .call(move |conn| {
            let tx = conn.transaction().map_err(|e| sql(&e))?;
            tx.execute("DELETE FROM inbox_seen", []).map_err(|e| sql(&e))?;
            {
                let mut stmt = tx
                    .prepare("INSERT INTO inbox_seen (key, size, mtime, file_id) VALUES (?1, ?2, ?3, ?4)")
                    .map_err(|e| sql(&e))?;
                for row in &rows {
                    stmt.execute(params![row.key, row.size, row.mtime, row.file_id])
                        .map_err(|e| sql(&e))?;
                }
            }
            tx.commit().map_err(|e| sql(&e))
        })
        .await
}
