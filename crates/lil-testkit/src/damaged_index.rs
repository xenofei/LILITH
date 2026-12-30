//! A state database whose `jobs_idem` index misses a job: damage that only SQLite's full check
//! sees (OPS-071, OPS-109).

use std::path::Path;

use rusqlite::Connection;

/// What SQLite's check `pragma` (`quick_check` or `integrity_check`) says of the database at
/// `db`: `ok`, or its lines.
///
/// # Panics
/// If the database can't be opened or the check doesn't run.
pub fn db_check(db: &Path, pragma: &str) -> String {
    let conn = open(db);
    let mut check = conn.prepare(&format!("PRAGMA {pragma}")).unwrap();
    let lines: Vec<String> = check
        .query_map([], |r| r.get(0))
        .and_then(Iterator::collect)
        .unwrap_or_else(|e| panic!("{pragma} of {} didn't run: {e}", db.display()));
    lines.join("; ")
}

/// Adds a job with an idempotency key to the state database at `db`, which no other connection
/// has open, and leaves it out of `jobs_idem`, the index that makes one key one job (CORE-016).
/// The index is taken out of the schema while the row is written, then put back as it was.
///
/// # Panics
/// If a step fails, or the database has no such index.
pub fn leave_a_job_out_of_its_index(db: &Path) {
    let conn = open(db);
    let (root, sql): (i64, String) = conn
        .query_row(
            "SELECT rootpage, sql FROM sqlite_schema WHERE name = 'jobs_idem'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("the database has the index jobs_idem");
    conn.execute_batch(
        "PRAGMA writable_schema = ON; DELETE FROM sqlite_schema WHERE name = 'jobs_idem';",
    )
    .unwrap();
    // A connection keeps the schema it read: the next one reads it without the index.
    drop(conn);
    let conn = open(db);
    conn.execute_batch(
        "INSERT INTO jobs (job_id, kind, lane, priority, module, args, status, attempt,
             created_utc, updated_utc, trace_id, idem_scope, idem_key, args_hash, expected_secs,
             expected_output_bytes, external_side_effects)
         VALUES ('unindexed', 'test', 'cpu', 'user', 'test', '{}', 'succeeded', 1, 1, 1, 't',
             'cli|none', 'unindexed', 'h', 0, 0, 0);
         PRAGMA writable_schema = ON;",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO sqlite_schema (type, name, tbl_name, rootpage, sql)
         VALUES ('index', 'jobs_idem', 'jobs', ?1, ?2)",
        rusqlite::params![root, sql],
    )
    .unwrap();
}

fn open(db: &Path) -> Connection {
    Connection::open(db).unwrap_or_else(|e| panic!("cannot open {}: {e}", db.display()))
}
