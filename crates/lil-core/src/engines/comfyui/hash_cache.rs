//! The cached hashes of the model files (CORE-130): the rows of `model_hashes` in the suite
//! `state.db`, read and written. Which row still holds for a file is its reader's to say
//! ([`super::inventory`]).

use std::collections::HashMap;

use rusqlite::params;

use crate::state::{StateDb, StateError};

/// A cached row: size, mtime, FileId, SHA-256, family and whether the family was read.
pub(super) type Row = (u64, i64, String, String, Option<String>, bool);

/// A row to write, by its path.
pub(super) type Fresh = (String, Row);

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
