//! The workspace `state.db` table `inbox_seen` (P4b-R35; workspace migration 10): the
//! output-relative paths the inbox has seen, so "new" means not in it.

use std::collections::HashSet;

use lil_platform::output_watch::OutputFile;
use rusqlite::params;

use crate::state::{StateDb, StateError};

/// The key of the row that marks the first run's seed done: never an output-relative path
/// (a path never starts with `:`).
pub(super) const SEEDED: &str = ":seeded";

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

/// One `inbox_seen` row.
#[derive(Debug, Clone)]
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
            mtime: file.identity.last_write / TICKS_PER_MS - EPOCH_GAP_MS,
            file_id: file.identity.file_id.map(|id| id.to_vec()),
        }
    }

    /// The first run's marker row.
    pub(super) fn seeded() -> SeenRow {
        SeenRow {
            key: SEEDED.to_string(),
            size: 0,
            mtime: 0,
            file_id: None,
        }
    }
}

/// Every key of the table.
pub(super) async fn load(state: &StateDb) -> Result<HashSet<String>, StateError> {
    state
        .call(|conn| {
            let mut stmt = conn
                .prepare("SELECT key FROM inbox_seen")
                .map_err(|e| sql(&e))?;
            stmt.query_map([], |r| r.get::<_, String>(0))
                .and_then(|rows| rows.collect::<rusqlite::Result<HashSet<_>>>())
                .map_err(|e| sql(&e))
        })
        .await
}

/// Adds `rows` in one transaction; a key already there keeps its row.
pub(super) async fn insert(state: &StateDb, rows: Vec<SeenRow>) -> Result<(), StateError> {
    if rows.is_empty() {
        return Ok(());
    }
    state
        .call(move |conn| {
            let tx = conn.transaction().map_err(|e| sql(&e))?;
            {
                let mut stmt = tx
                    .prepare(
                        "INSERT OR IGNORE INTO inbox_seen (key, size, mtime, file_id)
                         VALUES (?1, ?2, ?3, ?4)",
                    )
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
