//! The cached hashes of the model files (CORE-130): the rows of `model_hashes` in the suite
//! `state.db`, read and written, and which row still holds for a file ([`known_row`]).

use std::collections::HashMap;

use lil_platform::fs::FileIdentity;
use rusqlite::params;

use super::model_walk::identity_key;
use crate::state::{StateDb, StateError};

/// A cached row: size, mtime, FileId, SHA-256, family and whether the family was read.
pub(super) type Row = (u64, i64, String, String, Option<String>, bool);

/// A row to write, by its path.
pub(super) type Fresh = (String, Row);

/// A file whatever path leads to it (its volume and FileId; its path without them), its size
/// and its mtime.
pub(super) type SameFile = (String, u64, i64);

/// What tells the file at `path` with the identity `id` from every other one.
pub(super) fn same_file(path: &str, id: &FileIdentity) -> SameFile {
    let file = identity_key(id).unwrap_or_else(|| path.to_string());
    (file, id.size, id.last_write)
}

/// The rows of `cached` by the file they are of; one without a FileId has only its path.
pub(super) fn by_identity(cached: &HashMap<String, Row>) -> HashMap<SameFile, Row> {
    cached
        .values()
        .filter(|row| !row.2.is_empty())
        .map(|row| ((row.2.clone(), row.0, row.1), row.clone()))
        .collect()
}

/// The row that still holds for the file at `path` with the identity `id`: its own when its
/// size, mtime and FileId are those of `id`, else that of the same file reached through another
/// link.
pub(super) fn known_row<'a>(
    cached: &'a HashMap<String, Row>,
    by_identity: &'a HashMap<SameFile, Row>,
    path: &str,
    id: &FileIdentity,
) -> Option<&'a Row> {
    let file_id = identity_key(id).unwrap_or_default();
    cached
        .get(path)
        .filter(|row| row.0 == id.size && row.1 == id.last_write && row.2 == file_id)
        .or_else(|| by_identity.get(&same_file(path, id)))
}

/// Every cached row, by its file's path.
///
/// # Errors
/// The cache can't be read.
pub(super) async fn read_rows(db: &StateDb) -> Result<HashMap<String, Row>, StateError> {
    db.call(move |conn| {
        let run = || -> rusqlite::Result<HashMap<String, Row>> {
            let mut st = conn.prepare(
                "SELECT path, size, mtime, file_id, sha256, family, family_read \
                 FROM model_hashes",
            )?;
            let rows = st.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    (
                        r.get::<_, i64>(1)?.cast_unsigned(),
                        r.get::<_, i64>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, Option<String>>(5)?,
                        r.get::<_, i64>(6)? != 0,
                    ),
                ))
            })?;
            rows.collect()
        };
        run().map_err(|e| StateError::Io(e.to_string()))
    })
    .await
}

/// Writes the `fresh` rows and drops those of the paths `gone`, in one transaction.
///
/// # Errors
/// The cache can't be written; then nothing of it changed.
pub(super) async fn write_rows(
    db: &StateDb,
    fresh: Vec<Fresh>,
    gone: Vec<String>,
) -> Result<(), StateError> {
    db.call(move |conn| {
        let mut run = || -> rusqlite::Result<()> {
            let tx = conn.transaction()?;
            for (path, (size, mtime, file_id, sha256, family, read)) in &fresh {
                tx.execute(
                    "INSERT INTO model_hashes \
                     (path, size, mtime, file_id, sha256, family, family_read) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT(path) DO UPDATE SET \
                     size = ?2, mtime = ?3, file_id = ?4, sha256 = ?5, family = ?6, \
                     family_read = ?7",
                    params![
                        path,
                        size.cast_signed(),
                        mtime,
                        file_id,
                        sha256,
                        family,
                        i64::from(*read)
                    ],
                )?;
            }
            for path in &gone {
                tx.execute("DELETE FROM model_hashes WHERE path = ?1", [path])?;
            }
            tx.commit()
        };
        run().map_err(|e| StateError::Io(e.to_string()))
    })
    .await
}
