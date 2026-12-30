//! Reconcile (CORE-041, ARCH-079, ARCH-089, CORE-038, CORE-047): the walk, the per-file
//! decision, stable-snapshot hashing, manifests, `missing` files, the cold rebuild, the store's
//! change events and the background verification.
//!
//! **The walk** covers the workspace without `.git/` (at any depth), the root's workspace data
//! folders (`.lilith/` and the legacy one, `names::is_workspace_dir`) and `.trash/`, the store's
//! temp (`.<name>.lil-tmp-*`), backup (`.<name>.lil-bak-*`) and conflict (`*.lil-conflict-*`)
//! names, and their legacy twins (R4), and OS metadata files (`Thumbs.db`, `desktop.ini`,
//! `.DS_Store`, which are never indexed or hashed; ruling P2b-R32). It never follows a link: a
//! symbolic link, junction or mount point (a name-surrogate reparse point) is skipped, file or
//! folder.
//!
//! **Per file:**
//! 1. `probe.identity` (attribute-only).
//! 2. A cloud placeholder is `cloud_only` and is never opened for reading.
//! 3. Where the volume has stable ids (local NTFS or ReFS outside a sync root), the file is
//!    unchanged when size, last write, FileId and ChangeTime all match its row. Elsewhere (and
//!    when the file reports no FileId or ChangeTime) only size and last write are compared,
//!    and a file whose last write is within 2 s of the previous scan's start is hashed anyway.
//!    File ids only detect changes in place; the store's post-move identity is taken as is.
//! 4. Anything else is hashed through `probe.open_read`, and the identity is taken again: the
//!    digest counts only when size, last write and ChangeTime are unchanged. An unstable read,
//!    or a read that fails with error 32 or 33, parks the path: its row is kept as it was.
//!    A watcher batch re-checks every parked path at no cost; the background tick re-checks
//!    one when due, 1, 2, 4, 8 and 16 s apart ([`Index::retry_parked_due`]), and after those
//!    five (about 31 s) drops it: the next full rescan finds it by its changed identity.
//!
//! **Manifests** (`projects/<p>/assets/<a>/<name>.manifest.json`) are parsed into `assets`
//! (with the marks and the tile fields: `runs_waiting`, `external`, `working_doc`, `display`
//! from [`lil_schema::display_file`], `last_change` from the newest status-log entry, and the
//! region notes' `open_notes` and `notes_any` from [`lil_schema::notes`], CORE-180),
//! `asset_tags`, `take_marks` (the takes of every run not trashed, P4b-R40), `edges`,
//! `assets_fts` and `expected`. The folder is authoritative: one that doesn't parse,
//! or whose `asset_id` or `project` disagrees with its folder, is `needs_repair` and its asset
//! row is flagged; the manifest is never rewritten. Each asset row also keeps the manifest's
//! own `project` and `asset_id`, and after every run (and every store change) that touched an
//! asset, each row's `repair` and `needs_repair` are computed again across the workspace from
//! `creation_uuid` ([`refresh_repairs`], [`super::repair::detect`]; CORE-154): only the index
//! changes. A store change (and [`Index::set_state`]) recomputes only the rows near the asset
//! folders it touched ([`refresh_repairs_near`]), with the same result. Each asset row's
//! derived `stale` (CORE-048, I6; [`derive_stale`]) is set whenever the row is written, and set
//! again for the rows whose `input` or pin names, directly or through redirects, an asset whose
//! `approved_version` changed (or whose row came, went or was respelled), in the same
//! transaction; a cold rebuild sets every row's once the edges are in ([`derive_all_stale`]).
//! With [`ReconcileOrder::ManifestsFirst`] every manifest is looked at, and its results
//! written, before any other file.
//!
//! **Redirects:** whenever `registry/redirects.yaml`'s row is written (a reconcile or a store
//! change), `redirects` is rewritten from the file's bytes: for each `from`, the `to` a
//! resolution follows ([`newest_by_from`]). A file that is cloud-only or doesn't parse gives
//! none, with one log line; a file whose row goes gives none. Inside the index a name is live
//! when it has an asset row ([`Resolve`]); every row's derived `stale` is set again when the
//! redirects are rewritten.
//!
//! **Removed files:** a file the suite still expects on disk (a manifest, a file in its
//! manifest's `hashes`, a file of an open run: no status, or `open`, and not trashed) keeps its
//! row and last SHA-256 as `missing`; every other row of a removed file is deleted.
//!
//! **A file whose name is free only for a moment**, because the store is replacing it
//! ([`swap_in_progress`]), isn't removed: it is parked and its row kept, whatever the mode. So is
//! one that the walk didn't find and that is there again when the run settles what is gone. A
//! re-check then reads the file, or finds it gone once the replace has ended; at a path's last
//! re-check ([`PARKED_RETRIES`]) a replace said to go on counts no more.
//!
//! **A workspace folder that is missing** (deleted, moved, on an unplugged drive) isn't an empty
//! one: the run fails and settles nothing, also when the folder goes away while it runs
//! ([`workspace_folder`]).
//!
//! Rows are written compare-and-set: a reconcile's result for a file is dropped when the row
//! changed after the reconcile read it (a store write in between wins).

use std::collections::{HashMap, HashSet};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use lil_platform::Clock;
use lil_platform::fs::{FileIdentity, Probe};
use lil_platform::names::{
    BAK_MARKER, CONFLICT_MARKER, LEGACY_BAK_MARKER, LEGACY_CONFLICT_MARKER, LEGACY_TMP_MARKER,
    TMP_MARKER, is_workspace_dir,
};
use lil_protocol::codes;
use lil_schema::{LinkRef, Manifest, Version, check_rel_path, display_file, fold_tag, takes_of};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use super::{
    AssetRow, FileKind, FileRow, FileState, Index, IndexError, Mismatch, OnDisk, PARKED_MAX,
    PARKED_RETRIES, ParkedPath, ReconcileOrder, ReconcileReport, Scope, asset_folder_on_disk,
    asset_of, kind_of, lock, parked_gap, repair, sql, workspace_folder,
};
use crate::events::{Op, PlacedSink};
use crate::graph::is_stale;
use crate::graph::redirects::{
    MAX_HOPS, Name, REDIRECTS_YAML, Walk, newest_by_from, parse_redirects, walk as walk_redirects,
};
use crate::store::write::swap_in_progress;
use crate::store::{ChangeKind, StoreEvent, WsPath, lfs_pointer_oid, path_data, path_key};

/// A cold rebuild clears the index and trusts manifest hashes; a warm reconcile compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Warm,
    Cold,
}

const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
/// FILETIME units per second.
const TICKS: i64 = 10_000_000;
/// Seconds from 1601-01-01 to 1970-01-01.
const EPOCH_GAP: i64 = 11_644_473_600;
/// FAT write times have 2-second resolution.
const RECENT: i64 = 2 * TICKS;
/// The largest LFS pointer (git-lfs spec).
const LFS_POINTER_MAX: usize = 1024;

fn filetime_now(clock: &dyn Clock) -> i64 {
    let since = clock
        .utc_now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let ticks = i64::try_from(since.as_nanos() / 100).unwrap_or(i64::MAX);
    ticks.saturating_add(EPOCH_GAP * TICKS)
}

/// A FILETIME as Unix seconds.
fn unix_secs(filetime: i64) -> i64 {
    filetime.div_euclid(TICKS) - EPOCH_GAP
}

async fn blocking<T, F>(f: F) -> Result<T, IndexError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| IndexError::Io(format!("a blocking index call stopped: {e}")))
}

// ---------------------------------------------------------------------------------------------
// Rows.
// ---------------------------------------------------------------------------------------------

/// The columns [`db_file`] reads, in order.
pub(super) const FILE_COLUMNS: &str = "key, path, size, last_write, change_time, file_id, \
    volume_serial, attributes, sha256, state, verified";

/// A `files` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DbFile {
    pub(super) key: String,
    pub(super) path: String,
    pub(super) size: u64,
    pub(super) last_write: i64,
    pub(super) change_time: Option<i64>,
    pub(super) file_id: Option<[u8; 16]>,
    pub(super) volume_serial: u64,
    pub(super) attributes: u32,
    pub(super) sha256: Option<String>,
    pub(super) state: FileState,
    pub(super) verified: bool,
}

impl DbFile {
    fn new(
        path: &WsPath,
        id: &FileIdentity,
        sha256: Option<String>,
        state: FileState,
        verified: bool,
    ) -> DbFile {
        DbFile {
            key: path_key(path.as_str()),
            path: path.as_str().to_string(),
            size: id.size,
            last_write: id.last_write,
            change_time: id.change_time,
            file_id: id.file_id,
            volume_serial: id.volume_serial,
            attributes: id.attributes,
            sha256,
            state,
            verified,
        }
    }

    fn identity(&self) -> FileIdentity {
        FileIdentity {
            volume_serial: self.volume_serial,
            file_id: self.file_id,
            size: self.size,
            last_write: self.last_write,
            change_time: self.change_time,
            attributes: self.attributes,
        }
    }

    pub(super) fn into_row(self) -> FileRow {
        FileRow {
            identity: Some(self.identity()),
            path: WsPath::from_disk(self.path),
            size: self.size,
            sha256: self.sha256,
            state: self.state,
        }
    }

    /// What the compare-and-set compares.
    fn version(&self) -> (Option<&str>, u64, i64, Option<i64>, FileState) {
        (
            self.sha256.as_deref(),
            self.size,
            self.last_write,
            self.change_time,
            self.state,
        )
    }
}

/// A row of [`FILE_COLUMNS`].
pub(super) fn db_file(r: &rusqlite::Row<'_>) -> rusqlite::Result<DbFile> {
    let file_id: Option<Vec<u8>> = r.get(5)?;
    let size: i64 = r.get(2)?;
    let serial: i64 = r.get(6)?;
    let attributes: i64 = r.get(7)?;
    let state: String = r.get(9)?;
    Ok(DbFile {
        key: r.get(0)?,
        path: r.get(1)?,
        size: size.cast_unsigned(),
        last_write: r.get(3)?,
        change_time: r.get(4)?,
        file_id: file_id.and_then(|b| <[u8; 16]>::try_from(b.as_slice()).ok()),
        volume_serial: serial.cast_unsigned(),
        attributes: u32::try_from(attributes).unwrap_or(0),
        sha256: r.get(8)?,
        state: FileState::parse(&state),
        verified: r.get::<_, i64>(10)? != 0,
    })
}

fn upsert_file(tx: &Transaction<'_>, row: &DbFile) -> rusqlite::Result<()> {
    let (project, asset) = match asset_of(&row.path) {
        Some((p, a)) => (Some(p), Some(a)),
        None => (None, None),
    };
    let kind = kind_of(&WsPath::from_disk(row.path.clone())).as_str();
    tx.prepare_cached(
        "INSERT OR REPLACE INTO files (key, path, project, asset_id, size, last_write,
             change_time, file_id, volume_serial, attributes, sha256, state, verified, kind)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
    )?
    .execute(params![
        row.key,
        row.path,
        project,
        asset,
        row.size.cast_signed(),
        row.last_write,
        row.change_time,
        row.file_id.map(|f| f.to_vec()),
        row.volume_serial.cast_signed(),
        i64::from(row.attributes),
        row.sha256,
        row.state.as_str(),
        i64::from(row.verified),
        kind,
    ])?;
    Ok(())
}

fn current(tx: &Transaction<'_>, key: &str) -> rusqlite::Result<Option<DbFile>> {
    tx.prepare_cached(&format!("SELECT {FILE_COLUMNS} FROM files WHERE key = ?1"))?
        .query_row(params![key], db_file)
        .optional()
}

/// Whether the row of `key` is still what the reconcile read (`old`, or none).
fn unchanged_since(
    tx: &Transaction<'_>,
    key: &str,
    old: Option<&DbFile>,
) -> rusqlite::Result<bool> {
    let now = current(tx, key)?;
    Ok(match (old, now.as_ref()) {
        (None, None) => true,
        (Some(a), Some(b)) => a.version() == b.version(),
        _ => false,
    })
}

/// Rows whose key is `prefix` or under the folder `prefix`.
const UNDER: &str = "(key = ?1 OR (key > ?1 || '/' AND key < ?1 || '0'))";

/// The rows in `scope`, by key.
fn load_rows(conn: &Connection, scope: &Scope) -> rusqlite::Result<HashMap<String, DbFile>> {
    let mut rows = HashMap::new();
    match scope {
        Scope::All => {
            let mut stmt = conn.prepare(&format!("SELECT {FILE_COLUMNS} FROM files"))?;
            for row in stmt.query_map([], db_file)? {
                let row = row?;
                rows.insert(row.key.clone(), row);
            }
        }
        Scope::Paths(paths) => {
            let mut stmt =
                conn.prepare(&format!("SELECT {FILE_COLUMNS} FROM files WHERE {UNDER}"))?;
            for path in paths {
                for row in stmt.query_map(params![path_key(path.as_str())], db_file)? {
                    let row = row?;
                    rows.insert(row.key.clone(), row);
                }
            }
        }
    }
    Ok(rows)
}

/// The manifest keys of the asset rows.
fn load_manifests(conn: &Connection) -> rusqlite::Result<HashSet<String>> {
    let mut stmt = conn.prepare("SELECT manifest FROM assets")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    rows.map(|m| m.map(|m| path_key(&m))).collect()
}

// ---------------------------------------------------------------------------------------------
// The walk.
// ---------------------------------------------------------------------------------------------

/// A file the walk found.
#[derive(Debug, Clone)]
pub(super) struct Walked {
    rel: WsPath,
    key: String,
    abs: PathBuf,
    kind: FileKind,
}

fn walked(root: &Path, rel: String) -> Walked {
    let rel = WsPath::from_disk(rel);
    Walked {
        key: path_key(rel.as_str()),
        abs: rel.abs(root),
        kind: kind_of(&rel),
        rel,
    }
}

fn skip_folder(name: &str, at_root: bool) -> bool {
    name.eq_ignore_ascii_case(".git")
        || (at_root && (is_workspace_dir(name) || name.eq_ignore_ascii_case(".trash")))
}

/// The store's own names, with the new and the legacy markers (R4): a temp or backup dot-file,
/// or a conflict copy.
fn skip_file(name: &str) -> bool {
    let dot_marker = [TMP_MARKER, BAK_MARKER, LEGACY_TMP_MARKER, LEGACY_BAK_MARKER]
        .iter()
        .any(|m| name.contains(m));
    let conflict = name.contains(CONFLICT_MARKER) || name.contains(LEGACY_CONFLICT_MARKER);
    (name.starts_with('.') && dot_marker) || conflict || lil_schema::is_os_metadata(name)
}

/// Whether `name` is a conflict copy's (`*.lil-conflict-*`, or the legacy marker): never indexed
/// as a file, but listed in `conflicts`, `project.status`'s orphans (CORE-038).
fn is_conflict_copy(name: &str) -> bool {
    name.contains(CONFLICT_MARKER) || name.contains(LEGACY_CONFLICT_MARKER)
}

/// Whether a scoped path is a conflict copy in a folder the walk enters.
fn conflict_path(rel: &str) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    let (name, folders) = parts.split_last().expect("split gives one part at least");
    is_conflict_copy(name)
        && !folders
            .iter()
            .enumerate()
            .any(|(i, folder)| skip_folder(folder, i == 0))
}

/// Whether a scoped path is one the walk never enters.
fn skipped_path(rel: &str) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    parts
        .iter()
        .enumerate()
        .any(|(i, name)| skip_folder(name, i == 0))
        || parts.last().is_some_and(|name| skip_file(name))
}

/// What a walk lists folders through, the index's closed flag, which stops it, and where a
/// folder it can't list is reported.
struct Walker<'a> {
    probe: &'a dyn Probe,
    closed: &'a AtomicBool,
    diagnostics: &'a PlacedSink,
}

/// Every file under `dir` (`rel` is its workspace-relative path, empty at the root), and every
/// conflict copy, apart (`conflicts`, workspace-relative).
fn walk_dir(
    root: &Path,
    dir: &Path,
    rel: &str,
    walker: &Walker<'_>,
    out: &mut Vec<Walked>,
    conflicts: &mut Vec<String>,
) -> io::Result<()> {
    let mut folders = vec![(dir.to_path_buf(), rel.to_string())];
    while let Some((dir, rel)) = folders.pop() {
        if walker.closed.load(Ordering::Relaxed) {
            return Err(io::Error::other("the index closed"));
        }
        let entries = match walker.probe.read_dir(&dir) {
            Ok(entries) => {
                // Each folder and file is its own place's subject (`file:<name>`), within the
                // workspace, so a pass is a good run of that one folder's listing (QA-114).
                walker
                    .diagnostics
                    .file(&rel)
                    .passed(&codes::STORE_FILE_UNUSABLE, Op::of("index.list_folder"));
                entries
            }
            // The workspace folder itself: one that is missing isn't an empty one.
            Err(e) if rel.is_empty() => return Err(e),
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => {
                tracing::warn!(dir = %dir.display(), error = %e, "the index can't list a folder");
                let diagnostics = walker.diagnostics.file(&rel);
                diagnostics.report(
                    &codes::STORE_FILE_UNUSABLE,
                    Op::of("index.list_folder"),
                    &format!("The index can't list a folder, so its files are left out of search and lists ({e}): {rel}"),
                    path_data(&rel),
                );
                continue;
            }
        };
        let mut names: Vec<(String, std::fs::FileType)> = Vec::new();
        for entry in entries.flatten() {
            if let Ok(kind) = entry.file_type() {
                names.push((entry.file_name().to_string_lossy().into_owned(), kind));
            }
        }
        names.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, kind) in names {
            // A link (symbolic link, junction, mount point) is never followed or indexed.
            if kind.is_symlink() {
                continue;
            }
            let child = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            if kind.is_dir() {
                if !skip_folder(&name, rel.is_empty()) {
                    folders.push((dir.join(&name), child));
                }
            } else if is_conflict_copy(&name) {
                conflicts.push(child);
            } else if !skip_file(&name) {
                out.push(walked(root, child));
            }
        }
    }
    Ok(())
}

/// What a walk found.
type WalkFound = (Vec<Walked>, Vec<String>, Option<Vec<String>>);

/// The files of `scope`, its conflict copies (workspace-relative), and the key prefixes inside
/// which a row the walk didn't see is gone (`None`: every row). Folders are listed through
/// `probe`; a folder or path that can't be looked at is reported at `diagnostics`.
fn walk(
    root: &Path,
    scope: &Scope,
    probe: &dyn Probe,
    closed: &AtomicBool,
    diagnostics: &PlacedSink,
) -> io::Result<WalkFound> {
    let mut out = Vec::new();
    let mut conflicts = Vec::new();
    let walker = Walker {
        probe,
        closed,
        diagnostics,
    };
    match scope {
        Scope::All => {
            walk_dir(root, root, "", &walker, &mut out, &mut conflicts)?;
            Ok((out, conflicts, None))
        }
        Scope::Paths(paths) => {
            let mut prefixes = Vec::new();
            let mut seen = HashSet::new();
            for path in paths {
                if conflict_path(path.as_str()) {
                    // A conflict copy itself: its row follows the disk.
                    prefixes.push(path_key(path.as_str()));
                    let abs = lil_platform::fs::long_path(&path.abs(root));
                    if std::fs::symlink_metadata(abs).is_ok_and(|m| m.is_file()) {
                        conflicts.push(path.as_str().to_string());
                    }
                    continue;
                }
                if skipped_path(path.as_str()) {
                    continue;
                }
                prefixes.push(path_key(path.as_str()));
                let abs = path.abs(root);
                let looked = std::fs::symlink_metadata(lil_platform::fs::long_path(&abs));
                if looked.is_ok() {
                    diagnostics
                        .file(path.as_str())
                        .passed(&codes::STORE_FILE_UNUSABLE, Op::of("index.look_at"));
                }
                match looked {
                    Ok(meta) if meta.file_type().is_symlink() => {}
                    Ok(meta) if meta.is_dir() => {
                        walk_dir(root, &abs, path.as_str(), &walker, &mut out, &mut conflicts)?;
                    }
                    Ok(_) => out.push(walked(root, path.as_str().to_string())),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => {
                        tracing::warn!(path = %path, error = %e, "the index can't look at a path");
                        let diagnostics = diagnostics.file(path.as_str());
                        diagnostics.report(
                            &codes::STORE_FILE_UNUSABLE,
                            Op::of("index.look_at"),
                            &format!("The index can't look at a file or folder, so it is left out of search and lists ({e}): {path}"),
                            path_data(path.as_str()),
                        );
                    }
                }
            }
            out.retain(|w| seen.insert(w.key.clone()));
            Ok((out, conflicts, Some(prefixes)))
        }
    }
}

fn in_scope(key: &str, prefixes: Option<&[String]>) -> bool {
    match prefixes {
        None => true,
        Some(prefixes) => prefixes.iter().any(|p| {
            key == p
                || (key.len() > p.len()
                    && key.starts_with(p.as_str())
                    && key.as_bytes()[p.len()] == b'/')
        }),
    }
}

// ---------------------------------------------------------------------------------------------
// Reading files.
// ---------------------------------------------------------------------------------------------

/// A stable read: the digest, the LFS `oid` when the file is a pointer, the bytes when asked
/// for, and the identity after the read.
struct Read {
    sha256: String,
    lfs: Option<String>,
    bytes: Option<Vec<u8>>,
    after: FileIdentity,
}

enum ReadFail {
    /// Unstable, or held (32/33): parked.
    Parked,
    Gone,
    Other(io::Error),
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// Reads `abs` through `probe.open_read` and takes its identity again: the digest counts only
/// when size and last write are what `before` says, and ChangeTime too whenever both values
/// are present and the volume isn't FAT (`change_time`: FAT has no ChangeTime to trust).
fn read_stable(
    probe: &dyn Probe,
    abs: &Path,
    before: &FileIdentity,
    keep: bool,
    change_time: bool,
) -> Result<Read, ReadFail> {
    let fail = |e: io::Error| match e.raw_os_error() {
        Some(32 | 33) => ReadFail::Parked,
        _ if e.kind() == io::ErrorKind::NotFound => ReadFail::Gone,
        _ => ReadFail::Other(e),
    };
    let mut file = probe.open_read(abs).map_err(fail)?;
    let mut hasher = Sha256::new();
    let mut head = Vec::new();
    let mut bytes = keep.then(Vec::new);
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(fail)?;
        if n == 0 {
            break;
        }
        if head.len() < LFS_POINTER_MAX {
            let take = n.min(LFS_POINTER_MAX - head.len());
            head.extend_from_slice(&buf[..take]);
        }
        if let Some(bytes) = bytes.as_mut() {
            bytes.extend_from_slice(&buf[..n]);
        }
        hasher.update(&buf[..n]);
    }
    drop(file);
    let after = probe.identity(abs).map_err(fail)?;
    if after.size != before.size
        || after.last_write != before.last_write
        || (change_time
            && after.change_time.is_some()
            && before.change_time.is_some()
            && after.change_time != before.change_time)
    {
        return Err(ReadFail::Parked);
    }
    Ok(Read {
        sha256: hex(&hasher.finalize()),
        lfs: lfs_pointer_oid(&head),
        bytes,
        after,
    })
}

// ---------------------------------------------------------------------------------------------
// The per-file decision.
// ---------------------------------------------------------------------------------------------

/// What the walk's look at one file found.
#[derive(Debug)]
enum Outcome {
    Unchanged,
    /// A row to write: its content was hashed (`hashed`), and is new or different (`changed`).
    /// A manifest's bytes come along for the parse.
    Row {
        row: DbFile,
        hashed: bool,
        changed: bool,
        bytes: Option<Vec<u8>>,
    },
    /// A cloud placeholder: a row to write when it differs from the old one.
    Cloud(Option<DbFile>),
    Parked,
    Gone,
    /// An error, logged: the row stays as it is.
    Skip,
}

/// What every decision of one run shares.
struct Judge {
    probe: Arc<dyn Probe>,
    stable: bool,
    /// A FAT or exFAT volume: no ChangeTime to compare after a read.
    fat: bool,
    prev_scan: Option<i64>,
    rows: Arc<HashMap<String, DbFile>>,
    /// Manifest keys that have an asset row.
    known: Arc<HashSet<String>>,
    /// Cold rebuild: the hashes manifests record, by key, taken on trust (not read).
    trusted: Arc<HashMap<String, String>>,
    /// Warm reconcile: the hashes manifests record, by key, read after the manifests were
    /// re-parsed. A hashed file whose content differs stays unverified, so `verify_pending`
    /// reports it.
    recorded: Arc<HashMap<String, String>>,
    /// Where a file that can't be looked at or read, and a redirects file that can't be
    /// followed, are reported.
    diagnostics: PlacedSink,
}

impl Judge {
    fn same(&self, old: &DbFile, id: &FileIdentity) -> bool {
        if old.size != id.size || old.last_write != id.last_write {
            return false;
        }
        if self.stable && id.file_id.is_some() && id.change_time.is_some() {
            old.file_id == id.file_id
                && old.change_time == id.change_time
                && old.volume_serial == id.volume_serial
        } else {
            // Without stable ids, a file written within 2 s of the previous scan's start may
            // have changed inside the same FAT time tick.
            !self
                .prev_scan
                .is_some_and(|start| id.last_write >= start - RECENT)
        }
    }

    /// A good run of operation `op` on the file `w` (QA-114): its own place's subject, within
    /// the workspace.
    fn passed(&self, w: &Walked, op: Op<'_>) {
        self.diagnostics
            .file(w.rel.as_str())
            .passed(&codes::STORE_FILE_UNUSABLE, op);
    }

    fn decide(&self, w: &Walked) -> Outcome {
        let old = self.rows.get(&w.key);
        let id = match self.probe.identity(&w.abs) {
            Ok(id) => {
                self.passed(w, Op::of("index.look_at"));
                id
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Outcome::Gone,
            Err(e) if matches!(e.raw_os_error(), Some(32 | 33)) => return Outcome::Parked,
            Err(e) => {
                tracing::warn!(path = %w.rel, error = %e, "the index can't look at a file");
                let diagnostics = self.diagnostics.file(w.rel.as_str());
                diagnostics.report(
                    &codes::STORE_FILE_UNUSABLE,
                    Op::of("index.look_at"),
                    &format!(
                        "The index can't look at a file, so it is left out of search and lists ({e}): {}",
                        w.rel
                    ),
                    path_data(w.rel.as_str()),
                );
                return Outcome::Skip;
            }
        };
        if id.attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
            return Outcome::Skip;
        }
        if id.is_cloud_placeholder() {
            if old.is_some_and(|o| o.state == FileState::CloudOnly && self.same(o, &id)) {
                return Outcome::Cloud(None);
            }
            let sha = old
                .and_then(|o| o.sha256.clone())
                .or_else(|| self.trusted.get(&w.key).cloned());
            let verified = old.is_some_and(|o| o.verified);
            return Outcome::Cloud(Some(DbFile::new(
                &w.rel,
                &id,
                sha,
                FileState::CloudOnly,
                verified,
            )));
        }
        let manifest = w.kind == FileKind::Manifest;
        let keep = manifest || w.key == redirects_key();
        let look = match old {
            None => true,
            Some(o) => {
                !self.same(o, &id)
                    || matches!(o.state, FileState::Missing | FileState::CloudOnly)
                    || (manifest && !self.known.contains(&w.key))
            }
        };
        if !look {
            // Read before, as it is now: the read has nothing to do, and a healthy file is a
            // good run of it (QA-114).
            self.passed(w, Op::of("index.read_file"));
            return Outcome::Unchanged;
        }
        if !manifest && let Some(sha) = self.trusted.get(&w.key) {
            // Cold rebuild: the manifest's hash, unverified until `verify_pending` reads it.
            return Outcome::Row {
                row: DbFile::new(&w.rel, &id, Some(sha.clone()), FileState::Ok, false),
                hashed: false,
                changed: true,
                bytes: None,
            };
        }
        match read_stable(self.probe.as_ref(), &w.abs, &id, keep, !self.fat) {
            Ok(read) => {
                self.passed(w, Op::of("index.read_file"));
                let (sha, state) = match read.lfs {
                    Some(oid) => (oid, FileState::NotFetched),
                    None => {
                        let keep = old
                            .filter(|o| {
                                o.sha256.as_deref() == Some(read.sha256.as_str())
                                    && matches!(
                                        o.state,
                                        FileState::HumanEdit | FileState::NeedsRepair
                                    )
                            })
                            .map_or(FileState::Ok, |o| o.state);
                        (read.sha256, keep)
                    }
                };
                let changed = old.is_none_or(|o| o.sha256.as_deref() != Some(sha.as_str()));
                // Content its manifest doesn't record (an edit made outside, perhaps while no
                // core ran) stays unverified for `verify_pending` to report.
                let verified = self.recorded.get(&w.key).is_none_or(|want| *want == sha);
                Outcome::Row {
                    row: DbFile::new(&w.rel, &read.after, Some(sha), state, verified),
                    hashed: true,
                    changed,
                    bytes: read.bytes,
                }
            }
            Err(ReadFail::Parked) => Outcome::Parked,
            Err(ReadFail::Gone) => Outcome::Gone,
            Err(ReadFail::Other(e)) => {
                tracing::warn!(path = %w.rel, error = %e, "the index can't read a file");
                let diagnostics = self.diagnostics.file(w.rel.as_str());
                diagnostics.report(
                    &codes::STORE_FILE_UNUSABLE,
                    Op::of("index.read_file"),
                    &format!(
                        "The index can't read a file, so it is left out of search and lists ({e}): {}",
                        w.rel
                    ),
                    path_data(w.rel.as_str()),
                );
                Outcome::Skip
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Manifests.
// ---------------------------------------------------------------------------------------------

/// A manifest input or pin.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Edge {
    to_project: String,
    to_asset: String,
    to_version: Option<String>,
    kind: &'static str,
}

/// A file a manifest records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Expected {
    key: String,
    path: String,
    sha256: Option<String>,
    /// The suite still expects it on disk (in `hashes`, or a file of an `open` run).
    tracked: bool,
    /// It comes from a run's file list, not from `hashes` (a cold rebuild skips the files of
    /// an open run whose folder isn't on this machine, ruling P2b-R28).
    from_run: bool,
}

/// A take of a run not trashed: (run id, take number, flag, rating).
type TakeMark = (String, u32, Option<&'static str>, u8);

/// What a manifest says, read leniently.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Fields {
    asset_type: Option<String>,
    status: Option<String>,
    version: Option<String>,
    approved_version: Option<String>,
    creation_uuid: Option<String>,
    /// The manifest's own `project` and `asset_id` (strings as written; `None` when absent).
    manifest_project: Option<String>,
    manifest_asset_id: Option<String>,
    /// Both are strings when present (one that isn't can't name a place).
    place_strings: bool,
    edges: Vec<Edge>,
    expected: Vec<Expected>,
    body: String,
    /// As written.
    tags: Vec<String>,
    rating: u8,
    label: Option<&'static str>,
    /// Open runs, not trashed.
    runs_waiting: u32,
    /// The counted open region notes ([`lil_schema::notes::open_count`]).
    open_notes: u32,
    /// A counted region note, open or resolved ([`lil_schema::notes::any_counted`]).
    notes_any: bool,
    external: bool,
    working_doc: bool,
    /// JSON `{path, sha256, media_kind}`, `path` workspace-relative.
    display: Option<String>,
    /// JSON `{to, by, utc}`.
    last_change: Option<String>,
    takes: Vec<TakeMark>,
    /// The keys ([`path_key`]) of every run's id (trashed ones too), joined by `/`:
    /// `project.status`'s orphan runs are the run folders none of them names.
    run_keys: String,
    /// The keys of the versions recorded, joined by `,`: `approved_version` and each run's
    /// `signed_off.version` or an override's `overrides_auto_pick.version`.
    versions: String,
}

/// A parsed manifest, keyed by its folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Parsed {
    project: String,
    asset_id: String,
    manifest: WsPath,
    updated: i64,
    /// `None`: it doesn't parse (the asset row keeps its last values).
    fields: Option<Fields>,
    needs_repair: bool,
}

fn string(map: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    map.get(key).and_then(Value::as_str).map(str::to_string)
}

/// Parses the manifest `rel` (in the folder of `(project, asset_id)`) from `bytes`.
fn parse_manifest(rel: &WsPath, bytes: &[u8], last_write: i64) -> Option<Parsed> {
    let (project, asset_id) = asset_of(rel.as_str())?;
    let (project, asset_id) = (project.to_string(), asset_id.to_string());
    let updated = unix_secs(last_write);
    let parsed = std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| Manifest::parse(text).ok());
    let Some((manifest, _warnings)) = parsed else {
        return Some(Parsed {
            project,
            asset_id,
            manifest: rel.clone(),
            updated,
            fields: None,
            needs_repair: true,
        });
    };
    let map = manifest.as_map();
    let view = manifest.view();
    // The folder name is authoritative (CORE-047): a manifest that names another asset or
    // project (a folder copied or moved outside the suite) needs repair.
    let disagrees = |key: &str, folder: &str| match map.get(key) {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) => s != folder,
        Some(_) => true,
    };
    let own = |key: &str| match map.get(key) {
        None | Some(Value::Null) => (None, true),
        Some(Value::String(s)) => (Some(s.clone()), true),
        Some(_) => (None, false),
    };
    let ((manifest_project, project_ok), (manifest_asset_id, asset_ok)) =
        (own("project"), own("asset_id"));
    let canonical = format!("{asset_id}.manifest.json");
    let needs_repair = disagrees("asset_id", &asset_id)
        || disagrees("project", &project)
        || !rel.file_name().eq_ignore_ascii_case(&canonical);

    let mut edges = Vec::new();
    let mut link = |reference: &str, kind: &'static str| {
        let Ok(parsed) = reference.parse::<LinkRef>() else {
            return;
        };
        let (to_project, to_asset, to_version) = match parsed {
            LinkRef::Local { asset, version } => {
                (project.clone(), asset, Some(version.to_string()))
            }
            LinkRef::Project {
                slug,
                asset,
                version,
            } => (slug, asset, Some(version.to_string())),
            LinkRef::Library { item, version } => {
                ("lib".to_string(), item, Some(version.to_string()))
            }
            LinkRef::Style(_) => return,
        };
        edges.push(Edge {
            to_project,
            to_asset,
            to_version,
            kind,
        });
    };
    for input in &view.inputs {
        link(&input.r#ref, "input");
    }
    for pin in &view.pinned_inputs {
        link(&pin.r#ref, "pinned");
    }

    let base = format!("projects/{project}/assets/{asset_id}");
    let marks = manifest.marks();
    let live = |run: &&lil_schema::CandidateRun| run.trashed_utc.is_none();
    let runs_waiting = view
        .candidate_runs
        .iter()
        .filter(|run| run.is_open())
        .count();
    let takes: Vec<TakeMark> = view
        .candidate_runs
        .iter()
        .filter(live)
        .flat_map(|run| {
            takes_of(run).into_iter().map(|t| {
                (
                    run.run_id.clone(),
                    t.n,
                    t.flag.map(|f| f.as_str()),
                    t.rating,
                )
            })
        })
        .collect();
    // The notes module's own reading of which notes count, each read building its lookup
    // once, so this stays linear in the asset's notes.
    let open_notes = lil_schema::notes::open_count(&manifest);
    let notes_any = lil_schema::notes::any_counted(&manifest);
    let display = display_file(&manifest).map(|d| {
        serde_json::json!({
            "path": format!("{base}/{}", d.path),
            "sha256": d.sha256,
            "media_kind": d.media_kind.as_str(),
        })
        .to_string()
    });
    let last_change = manifest.status_log().last().map(|e| {
        serde_json::json!({"to": e.to.as_str(), "by": e.by.as_str(), "utc": e.utc}).to_string()
    });
    let mut expected: HashMap<String, Expected> = HashMap::new();
    for (inside, sha) in &view.hashes {
        let path = format!("{base}/{inside}");
        expected.insert(
            path_key(&path),
            Expected {
                key: path_key(&path),
                path,
                sha256: Some(sha.clone()),
                tracked: true,
                from_run: false,
            },
        );
    }
    for run in &view.candidate_runs {
        let open = run.is_open();
        for file in &run.files {
            let path = format!("{base}/{}", file.path);
            let key = path_key(&path);
            if expected.contains_key(&key) {
                continue;
            }
            expected.insert(
                key.clone(),
                Expected {
                    key,
                    path,
                    sha256: file.sha256.clone(),
                    tracked: open,
                    from_run: true,
                },
            );
        }
    }
    let mut expected: Vec<Expected> = expected.into_values().collect();
    expected.sort_by(|a, b| a.key.cmp(&b.key));

    let mut body = vec![asset_id.clone(), project.clone()];
    for key in [
        "type",
        "status",
        "name",
        "title",
        "notes",
        "notes_text",
        "description",
    ] {
        if let Some(text) = string(map, key) {
            body.push(text);
        }
    }
    if let Some(Value::Array(tags)) = map.get("tags") {
        body.extend(tags.iter().filter_map(Value::as_str).map(str::to_string));
    }
    Some(Parsed {
        project,
        asset_id,
        manifest: rel.clone(),
        updated,
        fields: Some(Fields {
            asset_type: string(map, "type"),
            status: string(map, "status"),
            version: string(map, "version"),
            approved_version: string(map, "approved_version"),
            creation_uuid: view.creation_uuid.clone(),
            manifest_project,
            manifest_asset_id,
            place_strings: project_ok && asset_ok,
            edges,
            expected,
            body: body.join(" "),
            tags: marks.tags,
            rating: marks.rating,
            label: marks.label.map(lil_schema::Label::as_str),
            runs_waiting: u32::try_from(runs_waiting).unwrap_or(u32::MAX),
            open_notes: u32::try_from(open_notes).unwrap_or(u32::MAX),
            notes_any,
            external: !view.external.is_empty(),
            working_doc: view.has_working_doc,
            display,
            last_change,
            takes,
            run_keys: view
                .candidate_runs
                .iter()
                .map(|run| path_key(&run.run_id))
                .collect::<Vec<_>>()
                .join("/"),
            versions: view
                .approved_version
                .into_iter()
                .chain(view.candidate_runs.iter().flat_map(|run| {
                    // An overridden automatic version stays recorded (P4b-R38).
                    run.signed_off.as_ref().into_iter().flat_map(|s| {
                        std::iter::once(s.version)
                            .chain(s.overrides_auto_pick.as_ref().map(|o| o.version))
                    })
                }))
                .map(|v| path_key(&v.to_string()))
                .collect::<Vec<_>>()
                .join(","),
        }),
        needs_repair,
    })
}

/// Whether the manifest `rel` is the one its folder uses: `<asset_id>.manifest.json`, or any
/// `*.manifest.json` when that one doesn't exist.
fn is_folder_manifest(root: &Path, rel: &WsPath) -> bool {
    let Some((_, asset_id)) = asset_of(rel.as_str()) else {
        return false;
    };
    let canonical = format!("{asset_id}.manifest.json");
    if rel.file_name().eq_ignore_ascii_case(&canonical) {
        return true;
    }
    let beside = rel.abs(root).with_file_name(canonical);
    lil_platform::fs::attributes(&beside).is_err()
}

/// Keeps one asset row per folder when `parsed` spells its folder in other capitals than a row
/// already does (a folder renamed only in case). With no row of the new spelling yet, the most
/// recently updated row of the folder (its values the likeliest to be current) is moved to it,
/// with everything that hangs off it, so the upsert
/// that follows overwrites it (a manifest that parses) or keeps its last values (one that
/// doesn't). Any other row of the folder first hands its expected files to the kept row, then
/// goes: a recorded file never stops being expected because its folder's spelling changed.
fn respell_asset(tx: &Transaction<'_>, parsed: &Parsed) -> rusqlite::Result<()> {
    let others: Vec<(i64, String, String)> = tx
        .prepare_cached(
            "SELECT id, project, asset_id FROM assets WHERE folder_key = ?1
             AND NOT (project = ?2 AND asset_id = ?3) ORDER BY updated DESC, id",
        )?
        .query_map(
            params![folder_key(parsed), parsed.project, parsed.asset_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?
        .collect::<rusqlite::Result<_>>()?;
    let (new_project, new_asset) = (parsed.project.as_str(), parsed.asset_id.as_str());
    let mut others = others.into_iter();
    let has_own: bool = tx
        .prepare_cached("SELECT 1 FROM assets WHERE project = ?1 AND asset_id = ?2")?
        .query_row(params![new_project, new_asset], |_| Ok(()))
        .optional()?
        .is_some();
    if !has_own && let Some((id, project, asset_id)) = others.next() {
        tx.execute(
            "UPDATE assets SET project = ?2, asset_id = ?3 WHERE id = ?1",
            params![id, new_project, new_asset],
        )?;
        // The inputs that named either spelling now find another row, or none.
        derive_stale_of_dependents(tx, &project, &asset_id)?;
        derive_stale_of_dependents(tx, new_project, new_asset)?;
        for table in ["asset_tags", "take_marks", "expected"] {
            tx.execute(
                &format!(
                    "UPDATE OR REPLACE {table} SET project = ?3, asset_id = ?4
                     WHERE project = ?1 AND asset_id = ?2"
                ),
                params![project, asset_id, new_project, new_asset],
            )?;
        }
        tx.execute(
            "UPDATE edges SET from_project = ?3, from_asset = ?4
             WHERE from_project = ?1 AND from_asset = ?2",
            params![project, asset_id, new_project, new_asset],
        )?;
    }
    for (id, project, asset_id) in others {
        // `expected` is keyed by the file, so the kept row has none of these yet.
        tx.execute(
            "UPDATE expected SET project = ?3, asset_id = ?4 WHERE project = ?1 AND asset_id = ?2",
            params![project, asset_id, new_project, new_asset],
        )?;
        delete_asset(tx, id, &project, &asset_id)?;
    }
    Ok(())
}

/// The case-folded key of the asset folder `projects/<p>/assets/<a>` (`assets.folder_key`).
fn folder_key(parsed: &Parsed) -> String {
    path_key(&format!(
        "projects/{}/assets/{}",
        parsed.project, parsed.asset_id
    ))
}

fn upsert_asset(
    tx: &Transaction<'_>,
    parsed: &Parsed,
    upkeep: StaleUpkeep,
) -> rusqlite::Result<()> {
    respell_asset(tx, parsed)?;
    let Some(fields) = &parsed.fields else {
        // It doesn't parse: flag the row and keep its last values, edges and expected files, but
        // not the runs and versions it recorded: its folders aren't judged for orphans.
        let existed =
            upkeep == StaleUpkeep::Each && has_row(tx, &parsed.project, &parsed.asset_id)?;
        tx.prepare_cached(
            "INSERT INTO assets (project, asset_id, manifest, updated, needs_repair,
                 manifest_parses, folder_key)
             VALUES (?1, ?2, ?3, ?4, 1, 0, ?5)
             ON CONFLICT (project, asset_id) DO UPDATE SET
                 manifest = excluded.manifest, updated = excluded.updated, needs_repair = 1,
                 manifest_parses = 0, folder_key = excluded.folder_key, run_keys = NULL,
                 versions = NULL",
        )?
        .execute(params![
            parsed.project,
            parsed.asset_id,
            parsed.manifest.as_str(),
            parsed.updated,
            folder_key(parsed)
        ])?;
        if upkeep == StaleUpkeep::Each {
            derive_stale(tx, &parsed.project, &parsed.asset_id)?;
            if !existed {
                // A new row: the names that led past it through redirects now stop here.
                derive_stale_of_dependents(tx, &parsed.project, &parsed.asset_id)?;
            }
        }
        return Ok(());
    };
    // The `approved_version` the row had (`None`: no row), to tell whether its dependents need
    // their flag again.
    let before: Option<Option<String>> = match upkeep {
        StaleUpkeep::Each => tx
            .prepare_cached(
                "SELECT approved_version FROM assets WHERE project = ?1 AND asset_id = ?2",
            )?
            .query_row(params![parsed.project, parsed.asset_id], |r| r.get(0))
            .optional()?,
        StaleUpkeep::AfterAll => None,
    };
    let id: i64 = tx
        .prepare_cached(
            "INSERT INTO assets (project, asset_id, asset_type, status, version, approved_version,
                 manifest, creation_uuid, updated, needs_repair, rating, label, runs_waiting,
                 external, working_doc, display, last_change, manifest_project,
                 manifest_asset_id, manifest_parses, folder_key, run_keys, versions, open_notes,
                 notes_any)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
                 ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25)
             ON CONFLICT (project, asset_id) DO UPDATE SET
                 asset_type = excluded.asset_type, status = excluded.status,
                 version = excluded.version, approved_version = excluded.approved_version,
                 manifest = excluded.manifest, creation_uuid = excluded.creation_uuid,
                 updated = excluded.updated, needs_repair = excluded.needs_repair,
                 rating = excluded.rating, label = excluded.label,
                 runs_waiting = excluded.runs_waiting, external = excluded.external,
                 working_doc = excluded.working_doc, display = excluded.display,
                 last_change = excluded.last_change, manifest_project = excluded.manifest_project,
                 manifest_asset_id = excluded.manifest_asset_id,
                 manifest_parses = excluded.manifest_parses, folder_key = excluded.folder_key,
                 run_keys = excluded.run_keys,
                 versions = excluded.versions, open_notes = excluded.open_notes,
                 notes_any = excluded.notes_any
             RETURNING id",
        )?
        .query_row(
            params![
                parsed.project,
                parsed.asset_id,
                fields.asset_type,
                fields.status,
                fields.version,
                fields.approved_version,
                parsed.manifest.as_str(),
                fields.creation_uuid,
                parsed.updated,
                i64::from(parsed.needs_repair),
                i64::from(fields.rating),
                fields.label,
                i64::from(fields.runs_waiting),
                i64::from(fields.external),
                i64::from(fields.working_doc),
                fields.display,
                fields.last_change,
                fields.manifest_project,
                fields.manifest_asset_id,
                i64::from(fields.place_strings),
                folder_key(parsed),
                fields.run_keys,
                fields.versions,
                i64::from(fields.open_notes),
                i64::from(fields.notes_any),
            ],
            |r| r.get(0),
        )?;
    tx.prepare_cached("DELETE FROM assets_fts WHERE rowid = ?1")?
        .execute(params![id])?;
    tx.prepare_cached("INSERT INTO assets_fts (rowid, body) VALUES (?1, ?2)")?
        .execute(params![id, fields.body])?;
    tx.prepare_cached("DELETE FROM asset_tags WHERE project = ?1 AND asset_id = ?2")?
        .execute(params![parsed.project, parsed.asset_id])?;
    for (pos, tag) in fields.tags.iter().enumerate() {
        // The tag is kept as written, at its place in the manifest's list; its fold is of the
        // trimmed tag, as the filter folds (a hand-written `" stone"` is found by `stone`). A
        // hand-written case-insensitive duplicate keeps the first spelling.
        tx.prepare_cached(
            "INSERT OR IGNORE INTO asset_tags (project, asset_id, tag, tag_fold, pos)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?
        .execute(params![
            parsed.project,
            parsed.asset_id,
            tag,
            fold_tag(tag.trim()),
            i64::try_from(pos).unwrap_or(i64::MAX)
        ])?;
    }
    tx.prepare_cached("DELETE FROM take_marks WHERE project = ?1 AND asset_id = ?2")?
        .execute(params![parsed.project, parsed.asset_id])?;
    for (run_id, take, flag, rating) in &fields.takes {
        tx.prepare_cached(
            "INSERT OR IGNORE INTO take_marks (project, asset_id, run_id, take, flag, rating)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?
        .execute(params![
            parsed.project,
            parsed.asset_id,
            run_id,
            take,
            flag,
            rating
        ])?;
    }
    tx.prepare_cached("DELETE FROM edges WHERE from_project = ?1 AND from_asset = ?2")?
        .execute(params![parsed.project, parsed.asset_id])?;
    for edge in &fields.edges {
        tx.prepare_cached(
            "INSERT INTO edges (from_project, from_asset, to_project, to_asset, to_version, kind)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?
        .execute(params![
            parsed.project,
            parsed.asset_id,
            edge.to_project,
            edge.to_asset,
            edge.to_version,
            edge.kind
        ])?;
    }
    tx.prepare_cached("DELETE FROM expected WHERE project = ?1 AND asset_id = ?2")?
        .execute(params![parsed.project, parsed.asset_id])?;
    for e in &fields.expected {
        tx.prepare_cached(
            "INSERT OR REPLACE INTO expected (key, path, project, asset_id, sha256, tracked)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?
        .execute(params![
            e.key,
            e.path,
            parsed.project,
            parsed.asset_id,
            e.sha256,
            i64::from(e.tracked)
        ])?;
    }
    if upkeep == StaleUpkeep::Each {
        derive_stale(tx, &parsed.project, &parsed.asset_id)?;
        // A new row also changes what the names that led past it through redirects reach.
        if before
            .as_ref()
            .is_none_or(|b| *b != fields.approved_version)
        {
            derive_stale_of_dependents(tx, &parsed.project, &parsed.asset_id)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The derived `stale` flag (CORE-048, I6).
// ---------------------------------------------------------------------------------------------

/// How a write keeps the derived `stale` flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StaleUpkeep {
    /// Each asset row written gets its flag; when its `approved_version` changed or the row is
    /// new, so do the rows whose inputs or pins name it, directly or through redirects; when the
    /// redirects are rewritten, every row.
    Each,
    /// Left to [`derive_all_stale`] once every row and edge is in (a cold rebuild).
    AfterAll,
}

/// Whether one input makes its asset stale ([`is_stale`], by semver): `to_version` is the
/// version the input names, `approved` its target's `approved_version`, `pinned` whether the
/// asset pins that target. Text that isn't a version makes nothing stale.
fn input_stale(to_version: Option<&str>, approved: Option<&str>, pinned: bool) -> bool {
    let (Some(to), Some(approved)) = (to_version, approved) else {
        return false;
    };
    match (to.parse::<Version>(), approved.parse::<Version>()) {
        (Ok(to), Ok(approved)) => is_stale(&to, Some(&approved), pinned),
        _ => false,
    }
}

/// Whether `(project, asset_id)` has an asset row.
fn has_row(tx: &Transaction<'_>, project: &str, asset_id: &str) -> rusqlite::Result<bool> {
    Ok(tx
        .prepare_cached("SELECT 1 FROM assets WHERE project = ?1 AND asset_id = ?2")?
        .query_row(params![project, asset_id], |_| Ok(()))
        .optional()?
        .is_some())
}

/// Resolves names to asset rows inside the index (module docs): a name with an asset row is
/// live and resolves to itself; any other follows the `redirects` table as a resolution does
/// ([`crate::graph::redirects::walk`]), and a loop, a 65th redirect or an end with no row
/// resolves to nothing. The `Resolver` judges liveness on disk instead, so a folder with no row
/// yet is passed through here until the next reconcile gives it one.
struct Resolve<'a, 'c> {
    tx: &'a Transaction<'c>,
    /// Whether the index keeps any redirect (most workspaces have none).
    redirects: bool,
    /// Each name looked up: the row it resolves to and that row's `approved_version`.
    seen: HashMap<Name, Option<(Name, Option<String>)>>,
}

impl<'a, 'c> Resolve<'a, 'c> {
    fn new(tx: &'a Transaction<'c>) -> rusqlite::Result<Self> {
        let redirects = tx.query_row("SELECT EXISTS (SELECT 1 FROM redirects)", [], |r| {
            r.get::<_, bool>(0)
        })?;
        Ok(Resolve {
            tx,
            redirects,
            seen: HashMap::new(),
        })
    }

    /// The `approved_version` of `name`'s row; `None` when it has no row.
    fn approved(&self, name: &Name) -> rusqlite::Result<Option<Option<String>>> {
        self.tx
            .prepare_cached(
                "SELECT approved_version FROM assets WHERE project = ?1 AND asset_id = ?2",
            )?
            .query_row(params![name.0, name.1], |r| r.get(0))
            .optional()
    }

    /// The row `name` resolves to, with its `approved_version`.
    fn row(&mut self, name: &Name) -> rusqlite::Result<Option<(Name, Option<String>)>> {
        if let Some(found) = self.seen.get(name) {
            return Ok(found.clone());
        }
        let found = match self.approved(name)? {
            Some(approved) => Some((name.clone(), approved)),
            None if !self.redirects => None,
            None => {
                let tx = self.tx;
                let walked = walk_redirects(
                    name,
                    |at| has_row(tx, &at.0, &at.1),
                    |at| {
                        tx.prepare_cached(
                            "SELECT to_project, to_asset FROM redirects
                             WHERE from_project = ?1 AND from_asset = ?2",
                        )?
                        .query_row(params![at.0, at.1], |r| Ok((r.get(0)?, r.get(1)?)))
                        .optional()
                    },
                )?;
                match walked {
                    Walk::Live(chain) => {
                        let end = chain.last().expect("a chain is never empty").clone();
                        self.approved(&end)?.map(|approved| (end, approved))
                    }
                    Walk::DeadEnd(_) | Walk::Cycle(_) | Walk::TooLong(_) => None,
                }
            }
        };
        self.seen.insert(name.clone(), found.clone());
        Ok(found)
    }
}

/// The input and pin edges, of one asset (`of`) or of all, from (`from_project`, `from_asset`).
const STALE_EDGES: &str = "
    SELECT from_project, from_asset, to_project, to_asset, to_version, kind FROM edges
    WHERE kind IN ('input', 'pinned')";

/// The assets the edges make derived-stale, among those of `of` (`None`: every asset): an
/// `input` whose name resolves to a row ([`Resolve`]) whose `approved_version` is newer than
/// the version it names, unless a pin of the same asset resolves to that same row.
fn stale_sources(tx: &Transaction<'_>, of: Option<&Name>) -> rusqlite::Result<HashSet<Name>> {
    type Edge = (Name, Name, Option<String>, String);
    let edge = |r: &rusqlite::Row<'_>| -> rusqlite::Result<Edge> {
        Ok((
            (r.get(0)?, r.get(1)?),
            (r.get(2)?, r.get(3)?),
            r.get(4)?,
            r.get(5)?,
        ))
    };
    let edges: Vec<Edge> = match of {
        Some(of) => tx
            .prepare_cached(&format!(
                "{STALE_EDGES} AND from_project = ?1 AND from_asset = ?2"
            ))?
            .query_map(params![of.0, of.1], edge)?
            .collect::<rusqlite::Result<_>>()?,
        None => tx
            .prepare(STALE_EDGES)?
            .query_map([], edge)?
            .collect::<rusqlite::Result<_>>()?,
    };
    let mut resolve = Resolve::new(tx)?;
    // Per source: its inputs (the row reached, the version named, the row's approved version)
    // and the rows its pins reach.
    type Inputs = Vec<(Name, Option<String>, Option<String>)>;
    let mut by_source: HashMap<Name, (Inputs, HashSet<Name>)> = HashMap::new();
    for (from, to, to_version, kind) in edges {
        let Some((row, approved)) = resolve.row(&to)? else {
            continue;
        };
        let (inputs, pins) = by_source.entry(from).or_default();
        if kind == "pinned" {
            pins.insert(row);
        } else {
            inputs.push((row, to_version, approved));
        }
    }
    Ok(by_source
        .into_iter()
        .filter(|(_, (inputs, pins))| {
            inputs.iter().any(|(row, to_version, approved)| {
                input_stale(
                    to_version.as_deref(),
                    approved.as_deref(),
                    pins.contains(row),
                )
            })
        })
        .map(|(source, _)| source)
        .collect())
}

/// Sets the derived `stale` of the asset row `(project, asset_id)` from its edges.
fn derive_stale(tx: &Transaction<'_>, project: &str, asset_id: &str) -> rusqlite::Result<()> {
    let name = (project.to_string(), asset_id.to_string());
    let stale = stale_sources(tx, Some(&name))?.contains(&name);
    tx.prepare_cached(
        "UPDATE assets SET stale = ?3 WHERE project = ?1 AND asset_id = ?2 AND stale <> ?3",
    )?
    .execute(params![project, asset_id, i64::from(stale)])?;
    Ok(())
}

/// Every name that resolves to `target` inside the index ([`Resolve`]): `target`, and each name
/// with no asset row whose redirects lead to it in at most [`MAX_HOPS`].
fn names_resolving_to(tx: &Transaction<'_>, target: &Name) -> rusqlite::Result<Vec<Name>> {
    let mut names = vec![target.clone()];
    let mut seen: HashSet<Name> = HashSet::from([target.clone()]);
    let mut frontier = vec![target.clone()];
    for _ in 0..MAX_HOPS {
        let mut next = Vec::new();
        for to in &frontier {
            let froms: Vec<Name> = tx
                .prepare_cached(
                    "SELECT r.from_project, r.from_asset FROM redirects r
                     WHERE r.to_project = ?1 AND r.to_asset = ?2
                     AND NOT EXISTS (SELECT 1 FROM assets a
                                     WHERE a.project = r.from_project
                                     AND a.asset_id = r.from_asset)",
                )?
                .query_map(params![to.0, to.1], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            for from in froms {
                if seen.insert(from.clone()) {
                    names.push(from.clone());
                    next.push(from);
                }
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    Ok(names)
}

/// Sets the derived `stale` again of every asset whose inputs or pins name `(project,
/// asset_id)`, directly or through redirects: its `approved_version` changed, or its row came,
/// went or was respelled.
fn derive_stale_of_dependents(
    tx: &Transaction<'_>,
    project: &str,
    asset_id: &str,
) -> rusqlite::Result<()> {
    let mut dependents: HashSet<Name> = HashSet::new();
    for name in names_resolving_to(tx, &(project.to_string(), asset_id.to_string()))? {
        let named: Vec<Name> = tx
            .prepare_cached(
                "SELECT DISTINCT from_project, from_asset FROM edges
                 WHERE to_project = ?1 AND to_asset = ?2 AND kind IN ('input', 'pinned')",
            )?
            .query_map(params![name.0, name.1], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        dependents.extend(named);
    }
    for (project, asset_id) in dependents {
        derive_stale(tx, &project, &asset_id)?;
    }
    Ok(())
}

/// Every asset row's derived `stale`, from every edge at once (a cold rebuild, once the rows
/// and edges are in; the redirects rewritten).
fn derive_all_stale(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    let stale = stale_sources(tx, None)?;
    tx.execute("UPDATE assets SET stale = 0 WHERE stale <> 0", [])?;
    let mut set = tx.prepare("UPDATE assets SET stale = 1 WHERE project = ?1 AND asset_id = ?2")?;
    for (project, asset_id) in &stale {
        set.execute(params![project, asset_id])?;
    }
    Ok(())
}

/// The key of `registry/redirects.yaml`'s row.
fn redirects_key() -> String {
    path_key(REDIRECTS_YAML)
}

/// The redirects the index keeps, from the redirects file's `bytes` (`None`: cloud-only, never
/// read): for each `from`, the `to` a resolution follows ([`newest_by_from`]). A file that is
/// cloud-only, isn't UTF-8 or doesn't parse gives none, with one log line, so every name
/// resolves to its own row only, as the `Resolver` sets such a file aside. One that isn't
/// UTF-8 or doesn't parse is reported at `diagnostics` (`manifest.needs_repair`); a cloud-only
/// one is the cloud drive's state, not damage, and is only logged.
fn followed_redirects(bytes: Option<&[u8]>, diagnostics: &PlacedSink) -> Vec<(Name, Name)> {
    let read = match bytes {
        None => Err("it is cloud-only".to_string()),
        Some(bytes) => std::str::from_utf8(bytes)
            .map_err(|_| "it is not UTF-8".to_string())
            .and_then(parse_redirects),
    };
    match read {
        Ok(entries) => {
            diagnostics.passed(
                &codes::MANIFEST_NEEDS_REPAIR,
                Op::of("index.read_redirects"),
            );
            let mut followed: Vec<(Name, Name)> =
                newest_by_from(entries.iter().map(|r| (&r.from, r.moved_utc.as_str())))
                    .into_iter()
                    .map(|(from, i)| (from, entries[i].to.clone()))
                    .collect();
            followed.sort();
            followed
        }
        Err(why) if bytes.is_none() => {
            tracing::info!(path = REDIRECTS_YAML, why = %why, "the index follows no redirect: the redirects file can't be read");
            Vec::new()
        }
        Err(why) => {
            tracing::warn!(path = REDIRECTS_YAML, why = %why, "the index follows no redirect: the redirects file can't be read");
            diagnostics.report(
                &codes::MANIFEST_NEEDS_REPAIR,
                Op::of("index.read_redirects"),
                &format!("The list of renamed assets can't be read, so links through it aren't followed until it is repaired: {REDIRECTS_YAML}\n{why}"),
                json!({"path": REDIRECTS_YAML}),
            );
            Vec::new()
        }
    }
}

/// Replaces the redirects the index keeps with `followed`; with [`StaleUpkeep::Each`], every
/// asset row's derived `stale` again.
fn write_redirects(
    tx: &Transaction<'_>,
    followed: &[(Name, Name)],
    upkeep: StaleUpkeep,
) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM redirects", [])?;
    let mut insert = tx.prepare_cached(
        "INSERT INTO redirects (from_project, from_asset, to_project, to_asset)
         VALUES (?1, ?2, ?3, ?4)",
    )?;
    for (from, to) in followed {
        insert.execute(params![from.0, from.1, to.0, to.1])?;
    }
    if upkeep == StaleUpkeep::Each {
        derive_all_stale(tx)?;
    }
    Ok(())
}

/// The index keeps no redirect once the redirects file's row is gone.
fn drop_redirects_if_gone(tx: &Transaction<'_>, upkeep: StaleUpkeep) -> rusqlite::Result<()> {
    let gone: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM redirects)
             AND NOT EXISTS (SELECT 1 FROM files WHERE key = ?1)",
        params![redirects_key()],
        |r| r.get(0),
    )?;
    if gone {
        write_redirects(tx, &[], upkeep)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Repairs (CORE-154).
// ---------------------------------------------------------------------------------------------

/// An asset row with what [`repair::detect`] reads (the other fields are left empty), and its
/// stored `repair` and `needs_repair`.
fn repair_input(r: &rusqlite::Row<'_>) -> rusqlite::Result<AssetRow> {
    Ok(AssetRow {
        project: r.get(0)?,
        asset_id: r.get(1)?,
        asset_type: None,
        status: None,
        version: None,
        approved_version: None,
        manifest: WsPath::from_disk(r.get(2)?),
        creation_uuid: r.get(3)?,
        updated: 0,
        needs_repair: r.get::<_, i64>(4)? != 0,
        tags: Vec::new(),
        rating: 0,
        label: None,
        runs_waiting: 0,
        open_notes: 0,
        notes_any: false,
        external: false,
        working_doc: false,
        display: None,
        last_change: None,
        repair: r
            .get::<_, Option<String>>(5)?
            .and_then(|t| serde_json::from_str(&t).ok()),
        manifest_project: r.get(6)?,
        manifest_asset_id: r.get(7)?,
        manifest_parses: r.get::<_, i64>(8)? != 0,
        stale: false,
    })
}

/// Recomputes every asset row's `repair` and `needs_repair` (CORE-154; [`repair`]): `detect`
/// over the live rows, those whose manifest isn't `missing` (a folder that is gone holds no
/// creation UUID). A gone folder (its manifest `missing`):
/// - whose creation UUID a live folder holds, with every file it still has a row for
///   `missing`, and whose folder is confirmed absent on disk (`NotFound` under `root`; a folder
///   that is there but can't be read is never taken for gone), is the old place of a move, not a
///   lost asset: its asset row and every row under it (files, tags, takes, edges, expected files,
///   text) leave the index, so it isn't listed, its files aren't `missing` and nothing says to put
///   it back;
/// - else it keeps today's `missing` listing, with no `repair` and the CORE-047 check alone as
///   `needs_repair`.
///
/// Only rows that change are written. It reads and writes the index only, never a manifest:
/// nothing is repaired by itself.
pub(super) fn refresh_repairs(tx: &Transaction<'_>, root: &Path) -> rusqlite::Result<()> {
    let missing: HashSet<String> = tx
        .prepare_cached("SELECT key FROM files WHERE state = 'missing' AND kind = 'other'")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let rows: Vec<AssetRow> = tx
        .prepare_cached(&format!("SELECT {REPAIR_COLUMNS} FROM assets"))?
        .query_map([], repair_input)?
        .collect::<rusqlite::Result<_>>()?;
    read_count(&rows);
    let (live, gone): (Vec<AssetRow>, Vec<AssetRow>) = rows
        .into_iter()
        .partition(|r| !missing.contains(&path_key(r.manifest.as_str())));
    settle_repairs(tx, root, live, gone, &|_| true)
}

/// The columns [`repair_input`] reads.
const REPAIR_COLUMNS: &str = "project, asset_id, manifest, creation_uuid, needs_repair, repair,
    manifest_project, manifest_asset_id, manifest_parses";

// The asset folders whose rows the repair refreshes on this thread have read (a unit test's
// log).
#[cfg(test)]
thread_local! {
    static REPAIR_ROWS_READ: std::cell::RefCell<std::collections::BTreeSet<String>> =
        const { std::cell::RefCell::new(std::collections::BTreeSet::new()) };
}

fn read_count(rows: &[AssetRow]) {
    #[cfg(test)]
    REPAIR_ROWS_READ.with(|log| {
        log.borrow_mut()
            .extend(rows.iter().map(|r| format!("{}/{}", r.project, r.asset_id)));
    });
    #[cfg(not(test))]
    let _ = rows;
}

/// What the rows of a change were or are, for [`refresh_repairs_near`] (CORE-154): their
/// creation UUIDs (lowercased, whether or not the manifest parses) and their places (each
/// folder and the place it claims, lowercased), the only things another row's `repair` reads
/// of them.
#[derive(Debug, Default)]
pub(super) struct Near {
    uuids: HashSet<String>,
    places: HashSet<(String, String)>,
}

impl Near {
    fn add(&mut self, row: &AssetRow) {
        if let Some(uuid) = row.creation_uuid.as_deref().filter(|u| !u.is_empty()) {
            self.uuids.insert(uuid.to_ascii_lowercase());
        }
        self.places.insert((
            row.project.to_ascii_lowercase(),
            row.asset_id.to_ascii_lowercase(),
        ));
        if let Some(((p, a), _)) = repair::claim(row) {
            self.places
                .insert((p.to_ascii_lowercase(), a.to_ascii_lowercase()));
        }
    }

    /// Adds the rows of the asset folders `folders` (by `assets.folder_key`) as they are now.
    pub(super) fn add_folders(
        &mut self,
        tx: &Transaction<'_>,
        folders: &HashSet<String>,
    ) -> rusqlite::Result<()> {
        let mut stmt = tx.prepare_cached(&format!(
            "SELECT {REPAIR_COLUMNS} FROM assets WHERE folder_key = ?1"
        ))?;
        for key in folders {
            let rows = stmt
                .query_map(params![key], repair_input)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            read_count(&rows);
            for row in &rows {
                self.add(row);
            }
        }
        Ok(())
    }

    /// The rows that hold one of the UUIDs, are at one of the places or claim one, by folder:
    /// indexed lookups only (`assets_by_uuid`, `assets_folder_key`, `assets_by_place`).
    fn rows(&self, tx: &Transaction<'_>) -> rusqlite::Result<HashMap<(String, String), AssetRow>> {
        let mut found = HashMap::new();
        let mut keep = |rows: Vec<AssetRow>| {
            read_count(&rows);
            for row in rows {
                found.insert((row.project.clone(), row.asset_id.clone()), row);
            }
        };
        let mut by_uuid = tx.prepare_cached(&format!(
            "SELECT {REPAIR_COLUMNS} FROM assets WHERE lower(creation_uuid) = ?1"
        ))?;
        for uuid in &self.uuids {
            keep(
                by_uuid
                    .query_map(params![uuid], repair_input)?
                    .collect::<rusqlite::Result<_>>()?,
            );
        }
        let mut at = tx.prepare_cached(&format!(
            "SELECT {REPAIR_COLUMNS} FROM assets WHERE folder_key = ?1"
        ))?;
        let mut claiming = tx.prepare_cached(&format!(
            "SELECT {REPAIR_COLUMNS} FROM assets
             WHERE lower(COALESCE(manifest_project, project)) = ?1
               AND lower(COALESCE(manifest_asset_id, asset_id)) = ?2"
        ))?;
        for (p, a) in &self.places {
            let folder = path_key(&format!("projects/{p}/assets/{a}"));
            keep(
                at.query_map(params![folder], repair_input)?
                    .collect::<rusqlite::Result<_>>()?,
            );
            keep(
                claiming
                    .query_map(params![p, a], repair_input)?
                    .collect::<rusqlite::Result<_>>()?,
            );
        }
        Ok(found)
    }
}

/// The asset folder key (`assets.folder_key`) of a file key under `projects/<p>/assets/<a>/`,
/// or of that folder itself.
pub(super) fn folder_key_of(key: &str) -> Option<String> {
    let mut parts = key.splitn(5, '/');
    let (projects, p, assets, a) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    (projects == path_key("projects")
        && assets == path_key("assets")
        && !p.is_empty()
        && !a.is_empty())
    .then(|| format!("{projects}/{p}/{assets}/{a}"))
}

/// [`refresh_repairs`] for a change to the asset folders `folders` (by folder key) alone, whose
/// rows were `before` before the change (CORE-154): only the rows whose `repair` can read one
/// of those rows, old or new (sharing a creation UUID, at one of their places or claiming
/// one), are recomputed, against every row they read in turn; no other folder's row is read,
/// and each lookup is indexed. Every row ends as the full refresh leaves it. The full refresh
/// stays for reconciles and cold rebuilds.
pub(super) fn refresh_repairs_near(
    tx: &Transaction<'_>,
    root: &Path,
    mut before: Near,
    folders: &HashSet<String>,
) -> rusqlite::Result<()> {
    before.add_folders(tx, folders)?;
    let affected = before.rows(tx)?;
    let mut reads = Near::default();
    for row in affected.values() {
        reads.add(row);
    }
    let context = reads.rows(tx)?;
    let mut is_missing = tx.prepare_cached(
        "SELECT 1 FROM files WHERE key = ?1 AND state = 'missing' AND kind = 'other'",
    )?;
    let mut live = Vec::new();
    let mut gone = Vec::new();
    for row in context.into_values() {
        if is_missing.exists(params![path_key(row.manifest.as_str())])? {
            gone.push(row);
        } else {
            live.push(row);
        }
    }
    drop(is_missing);
    settle_repairs(tx, root, live, gone, &|row| {
        affected.contains_key(&(row.project.clone(), row.asset_id.clone()))
    })
}

/// The body of [`refresh_repairs`] over `live` and `gone` (its docs): a gone folder is dropped,
/// and a row's `repair` written, only when `mine` holds for it.
fn settle_repairs(
    tx: &Transaction<'_>,
    root: &Path,
    live: Vec<AssetRow>,
    gone: Vec<AssetRow>,
    mine: &dyn Fn(&AssetRow) -> bool,
) -> rusqlite::Result<()> {
    let found = repair::detect_known(&live, &gone);
    let live_uuids: HashSet<String> = live.iter().filter_map(repair::uuid_key).collect();
    let live_folders: HashSet<String> = live
        .iter()
        .map(|r| path_key(&format!("projects/{}/assets/{}", r.project, r.asset_id)))
        .collect();
    // The places live disagreeing folders name, with their UUIDs: a gone row one of them names
    // with another UUID is evidence that place held another asset, so it is kept, and one disk
    // gives one answer from one refresh to the next.
    let mut claimed: HashMap<String, Vec<Option<String>>> = HashMap::new();
    for r in &live {
        if let Some(((p, a), uuid)) = repair::claim(r) {
            claimed
                .entry(path_key(&format!("projects/{p}/assets/{a}")))
                .or_default()
                .push(uuid);
        }
    }
    let mut kept = Vec::with_capacity(gone.len());
    for row in gone {
        if !mine(&row) {
            kept.push(row);
            continue;
        }
        let folder = path_key(&format!("projects/{}/assets/{}", row.project, row.asset_id));
        let mine = repair::uuid_key(&row);
        let evidence = claimed
            .get(&folder)
            .is_some_and(|uuids| uuids.iter().any(|u| *u != mine));
        let moved_away = mine.as_ref().is_some_and(|u| live_uuids.contains(u))
            && !live_folders.contains(&folder)
            && !evidence;
        let all_missing = moved_away
            && tx
                .prepare_cached(&format!(
                    "SELECT count(*) FROM files WHERE {UNDER} AND state != 'missing'"
                ))?
                .query_row(params![folder], |r| r.get::<_, i64>(0))?
                == 0;
        if all_missing && folder_absent(root, &row) {
            tx.execute(&format!("DELETE FROM files WHERE {UNDER}"), params![folder])?;
            delete_assets_under(tx, &folder)?;
        } else {
            kept.push(row);
        }
    }
    let gone = kept;
    let mut update = tx.prepare_cached(
        "UPDATE assets SET repair = ?3, needs_repair = ?4 WHERE project = ?1 AND asset_id = ?2",
    )?;
    // A gone folder needs no repair of its own (its manifest is listed as `missing`); it keeps
    // the CORE-047 check alone, as before it went.
    let kinds = live
        .iter()
        .map(|row| {
            let kind = found
                .get(&(row.project.clone(), row.asset_id.clone()))
                .cloned();
            let needs = kind.is_some();
            (row, kind, needs)
        })
        .chain(
            gone.iter()
                .map(|row| (row, None, repair::needs_repair_alone(row))),
        );
    for (row, kind, needs) in kinds.filter(|(row, _, _)| mine(row)) {
        let value = kind.as_ref().map(repair::RepairKind::to_json);
        if value != row.repair || needs != row.needs_repair {
            update.execute(params![
                row.project,
                row.asset_id,
                value.map(|v| v.to_string()),
                i64::from(needs)
            ])?;
        }
    }
    Ok(())
}

/// Whether the asset folder of `row` is confirmed absent on disk ([`OnDisk::Absent`]): any
/// other answer (there, a file, access denied, …) says nothing about absence.
fn folder_absent(root: &Path, row: &AssetRow) -> bool {
    asset_folder_on_disk(root, &row.project, &row.asset_id) == OnDisk::Absent
}

/// `projects/<p>/assets/<a>/candidates/<run>` of a file in a run's folder: the `candidates`
/// segment of the asset's own layout, the last one before the run, so a project or an asset
/// called `candidates` is never taken for it.
fn run_folder(path: &str) -> Option<&str> {
    if kind_of(&WsPath::from_disk(path.to_string())) != FileKind::Candidate {
        return None;
    }
    // The sixth `/` ends `projects/<p>/assets/<a>/candidates/<run>`.
    path.match_indices('/').nth(5).map(|(end, _)| &path[..end])
}

/// The keys of open-run files whose `candidates/<run>/` folder doesn't exist (ruling P2b-R28):
/// `candidates/` is gitignored (CORE-032), so on a fresh clone a manifest lists runs whose
/// files were never on this machine. A cold rebuild doesn't call those `missing`; a file gone
/// from a run folder that is there still is, and `hashes` entries always are. Only `NotFound`
/// (a missing parent folder gives it too) confirms a folder absent. A run folder that can't be
/// looked at (any other error taking its identity: access denied, …) gets no exemption: its
/// expected files the walk didn't find are listed as `missing`, as anywhere else.
async fn runs_elsewhere(index: &Index, parsed: &[Parsed]) -> Result<HashSet<String>, IndexError> {
    let mut by_folder: HashMap<String, Vec<String>> = HashMap::new();
    for e in parsed
        .iter()
        .flat_map(|p| p.fields.iter().flat_map(|f| &f.expected))
        .filter(|e| e.from_run && e.tracked)
    {
        if let Some(folder) = run_folder(&e.path) {
            by_folder
                .entry(folder.to_string())
                .or_default()
                .push(e.key.clone());
        }
    }
    if by_folder.is_empty() {
        return Ok(HashSet::new());
    }
    let (probe, root) = (index.probe.clone(), index.root.clone());
    blocking(move || {
        by_folder
            .into_iter()
            .filter(|(folder, _)| {
                matches!(
                    probe.identity(&WsPath::from_disk(folder.clone()).abs(&root)),
                    Err(e) if e.kind() == io::ErrorKind::NotFound
                )
            })
            .flat_map(|(_, keys)| keys)
            .collect()
    })
    .await
}

/// Removes the asset rows whose manifest is `key` or under it, with their tags, takes, edges,
/// text and expected files (the store moved the folder or the manifest away).
fn delete_assets_under(tx: &Transaction<'_>, key: &str) -> rusqlite::Result<()> {
    // A path in an asset folder (or the folder) can only hold that folder's manifest, found by
    // its folder key (CORE-154); a path elsewhere under `projects` may hold any, and one
    // outside it none.
    let projects = path_key("projects");
    let folder = folder_key_of(key);
    if folder.is_none() && key != projects && !key.starts_with(&format!("{projects}/")) {
        return Ok(());
    }
    let mut stmt = tx.prepare_cached(if folder.is_some() {
        "SELECT id, project, asset_id, manifest FROM assets WHERE folder_key = ?1"
    } else {
        "SELECT id, project, asset_id, manifest FROM assets WHERE ?1 IS NULL"
    })?;
    let doomed: Vec<(i64, String, String)> = stmt
        .query_map(params![folder], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, String>(3)?))
        })?
        .filter_map(Result::ok)
        .filter(|(_, _, _, manifest)| in_scope(&path_key(manifest), Some(&[key.to_string()])))
        .map(|(id, p, a, _)| (id, p, a))
        .collect();
    drop(stmt);
    for (id, project, asset_id) in doomed {
        delete_asset(tx, id, &project, &asset_id)?;
    }
    Ok(())
}

/// Removes the asset row `id` (`project`/`asset_id` as that row spells them) with its tags,
/// takes, edges, text and expected files; the assets whose `input` named it get their derived
/// `stale` again.
fn delete_asset(
    tx: &Transaction<'_>,
    id: i64,
    project: &str,
    asset_id: &str,
) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM assets WHERE id = ?1", params![id])?;
    tx.execute("DELETE FROM assets_fts WHERE rowid = ?1", params![id])?;
    for table in ["asset_tags", "take_marks"] {
        tx.execute(
            &format!("DELETE FROM {table} WHERE project = ?1 AND asset_id = ?2"),
            params![project, asset_id],
        )?;
    }
    tx.execute(
        "DELETE FROM edges WHERE from_project = ?1 AND from_asset = ?2",
        params![project, asset_id],
    )?;
    tx.execute(
        "DELETE FROM expected WHERE project = ?1 AND asset_id = ?2",
        params![project, asset_id],
    )?;
    derive_stale_of_dependents(tx, project, asset_id)
}

/// Whether the suite still expects the file of `key` on disk.
fn tracked(tx: &Transaction<'_>, key: &str, path: &str) -> rusqlite::Result<bool> {
    if kind_of(&WsPath::from_disk(path.to_string())) == FileKind::Manifest {
        return Ok(true);
    }
    Ok(tx
        .prepare_cached("SELECT tracked FROM expected WHERE key = ?1")?
        .query_row(params![key], |r| r.get::<_, i64>(0))
        .optional()?
        .is_some_and(|t| t != 0))
}

// ---------------------------------------------------------------------------------------------
// One run.
// ---------------------------------------------------------------------------------------------

/// The results of looking at a list of files.
#[derive(Default)]
struct Looked {
    rows: Vec<(DbFile, Option<DbFile>)>,
    parsed: Vec<Parsed>,
    /// The redirects file's, when its row is among `rows`.
    redirects: Option<Vec<(Name, Name)>>,
    /// Keys the walk saw that are still there (or parked).
    present: HashSet<String>,
}

/// Parks `path` for a later re-check.
fn park(index: &Index, path: &WsPath, report: &mut ReconcileReport) {
    let key = path_key(path.as_str());
    report.parked.push(path.clone());
    let mut parked = lock(&index.parked);
    if parked.contains_key(&key) || parked.len() < PARKED_MAX {
        // A path parked again keeps its count and due time: only the tick's re-checks move
        // them (`Index::retry_parked_due`).
        parked.entry(key).or_insert_with(|| ParkedPath {
            path: path.clone(),
            retries: 0,
            due: index.clock.monotonic() + parked_gap(0),
        });
    } else {
        tracing::info!(path = %path, "too many parked files; the next rescan looks at this one");
    }
}

/// Which of the files `unseen` by the run's looks aren't gone: the store is replacing the file
/// now (not asked for the keys in `given_up`), or the file is there again, as after a replace
/// that ended meanwhile. The replace is asked for first: one that ends in between has put the
/// file back by the second question.
///
/// Files in a folder the walk doesn't reach (gone, behind a link, or one that can't be listed)
/// are as gone as the walk says. A folder is listed once for all its files, and again only for a
/// file in a folder where the store has a working file.
fn not_gone(
    root: &Path,
    probe: &dyn Probe,
    unseen: Vec<WsPath>,
    given_up: &HashSet<String>,
) -> Vec<WsPath> {
    // By folder: whether the store has a working file there; `None` for one not reached.
    let mut folders: HashMap<String, Option<bool>> = HashMap::new();
    let there = |path: &WsPath| {
        let (folder, name) = path
            .as_str()
            .rsplit_once('/')
            .unwrap_or(("", path.as_str()));
        let dir = folder.split('/').fold(root.to_path_buf(), |d, c| d.join(c));
        let working = *folders
            .entry(folder.to_string())
            .or_insert_with(|| working_files(root, probe, folder));
        working.is_some_and(|working| {
            (working
                && !given_up.contains(&path_key(path.as_str()))
                && swap_in_progress(&dir, name))
                || std::fs::symlink_metadata(lil_platform::fs::long_path(&dir.join(name)))
                    .is_ok_and(|m| m.is_file())
        })
    };
    unseen.into_iter().filter(there).collect()
}

/// Whether one of the store's own names is in `folder` (workspace-relative); `None` when the
/// walk doesn't reach it.
fn working_files(root: &Path, probe: &dyn Probe, folder: &str) -> Option<bool> {
    let mut dir = root.to_path_buf();
    let mut entries = probe.read_dir(&dir).ok()?;
    for part in folder.split('/').filter(|part| !part.is_empty()) {
        dir.push(part);
        let meta = std::fs::symlink_metadata(lil_platform::fs::long_path(&dir)).ok()?;
        if !meta.is_dir() {
            return None;
        }
        entries = probe.read_dir(&dir).ok()?;
    }
    Some(
        entries
            .flatten()
            .any(|entry| skip_file(&entry.file_name().to_string_lossy())),
    )
}

/// Looks at `files` on a blocking thread and folds the outcomes into `report`.
async fn look(
    index: &Index,
    judge: Arc<Judge>,
    files: Vec<Walked>,
    report: &mut ReconcileReport,
) -> Result<Looked, IndexError> {
    let closed = index.closed.clone();
    let root = index.root.clone();
    let decided = blocking(move || {
        let mut out = Vec::with_capacity(files.len());
        for w in files {
            if closed.load(Ordering::Relaxed) {
                return Err(IndexError::ActorGone);
            }
            let outcome = judge.decide(&w);
            let parsed = match &outcome {
                Outcome::Row {
                    row,
                    bytes: Some(bytes),
                    ..
                } if is_folder_manifest(&root, &w.rel) => {
                    parse_manifest(&w.rel, bytes, row.last_write)
                }
                _ => None,
            };
            let redirects = match &outcome {
                _ if w.key != redirects_key() => None,
                Outcome::Row { bytes, .. } => {
                    Some(followed_redirects(bytes.as_deref(), &judge.diagnostics))
                }
                Outcome::Cloud(Some(_)) => Some(followed_redirects(None, &judge.diagnostics)),
                _ => None,
            };
            let old = judge.rows.get(&w.key).cloned();
            out.push((w, outcome, parsed, redirects, old));
        }
        Ok(out)
    })
    .await??;

    let mut looked = Looked::default();
    for (w, outcome, parsed, redirects, old) in decided {
        if redirects.is_some() {
            looked.redirects = redirects;
        }
        match outcome {
            Outcome::Unchanged => {
                report.unchanged += 1;
                looked.present.insert(w.key.clone());
                lock(&index.parked).remove(&w.key);
            }
            Outcome::Row {
                mut row,
                hashed,
                changed,
                ..
            } => {
                looked.present.insert(w.key.clone());
                lock(&index.parked).remove(&w.key);
                if hashed {
                    report.hashed += 1;
                }
                if changed {
                    report.changed.push(w.rel.clone());
                }
                if let Some(parsed) = parsed {
                    if parsed.needs_repair {
                        row.state = FileState::NeedsRepair;
                        report.needs_repair.push(w.rel.clone());
                    } else if row.state == FileState::NeedsRepair {
                        row.state = FileState::Ok;
                    }
                    looked.parsed.push(parsed);
                }
                looked.rows.push((row, old));
            }
            Outcome::Cloud(row) => {
                looked.present.insert(w.key.clone());
                report.cloud_only.push(w.rel.clone());
                if let Some(row) = row {
                    looked.rows.push((row, old));
                } else {
                    report.unchanged += 1;
                }
            }
            Outcome::Parked => {
                looked.present.insert(w.key.clone());
                park(index, &w.rel, report);
            }
            Outcome::Skip => {
                looked.present.insert(w.key.clone());
            }
            Outcome::Gone => {}
        }
    }
    Ok(looked)
}

/// Writes `rows` (compare-and-set) and the asset rows of the manifests among them whose row
/// was written, keeping their derived `stale` as `upkeep` says; the redirects when the
/// redirects file's row was written.
fn write_rows(
    tx: &Transaction<'_>,
    rows: &[(DbFile, Option<DbFile>)],
    parsed: &[Parsed],
    redirects: Option<&[(Name, Name)]>,
    cas: bool,
    upkeep: StaleUpkeep,
) -> rusqlite::Result<()> {
    let mut written = HashSet::new();
    for (row, old) in rows {
        if cas && !unchanged_since(tx, &row.key, old.as_ref())? {
            tracing::debug!(path = %row.path, "a row changed during the reconcile; the newer one stays");
            continue;
        }
        upsert_file(tx, row)?;
        written.insert(row.key.clone());
    }
    for p in parsed {
        if written.contains(&path_key(p.manifest.as_str())) {
            upsert_asset(tx, p, upkeep)?;
        }
    }
    if let Some(redirects) = redirects
        && written.contains(&redirects_key())
    {
        write_redirects(tx, redirects, upkeep)?;
    }
    Ok(())
}

/// What the workspace volume says: whether its FileId and ChangeTime can be trusted, and
/// whether it is FAT or exFAT. Unreadable facts count as no stable ids, and not FAT (CORE-041
/// clarification).
async fn volume_facts(index: &Index) -> Result<(bool, bool), IndexError> {
    let (probe, root) = (index.probe.clone(), index.root.clone());
    Ok(match blocking(move || probe.volume_info(&root)).await? {
        Ok(volume) => (volume.stable_ids(), is_fat(&volume.fs_name)),
        Err(e) => {
            tracing::debug!(error = %e, "the volume facts can't be read; file ids aren't trusted");
            (false, false)
        }
    })
}

/// `FAT`, `FAT12`, `FAT16`, `FAT32` or `exFAT`, in any case.
fn is_fat(fs_name: &str) -> bool {
    let fs_name = fs_name.to_ascii_lowercase();
    fs_name.starts_with("fat") || fs_name == "exfat"
}

/// The hashes the manifests record for the files in `scope`, by key.
fn load_recorded(conn: &Connection, scope: &Scope) -> rusqlite::Result<HashMap<String, String>> {
    let pair = |r: &rusqlite::Row<'_>| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?));
    let mut out = HashMap::new();
    match scope {
        Scope::All => {
            let mut stmt =
                conn.prepare("SELECT key, sha256 FROM expected WHERE sha256 IS NOT NULL")?;
            for row in stmt.query_map([], pair)? {
                let (key, sha) = row?;
                out.insert(key, sha);
            }
        }
        Scope::Paths(paths) => {
            let mut stmt = conn.prepare(&format!(
                "SELECT key, sha256 FROM expected WHERE sha256 IS NOT NULL AND {UNDER}"
            ))?;
            for path in paths {
                for row in stmt.query_map(params![path_key(path.as_str())], pair)? {
                    let (key, sha) = row?;
                    out.insert(key, sha);
                }
            }
        }
    }
    Ok(out)
}

/// The store's changes `apply_events` wrote: replayed in a cold rebuild's own transaction
/// when they landed while it ran, so the rebuild never loses or reverts one.
#[derive(Debug, Clone, Default)]
pub(super) struct StoreChanges {
    removed: Vec<String>,
    rows: Vec<DbFile>,
    parsed: Vec<Parsed>,
    /// The redirects file's, when its row is among `rows`.
    redirects: Option<Vec<(Name, Name)>>,
}

impl StoreChanges {
    /// The asset folders (by folder key) the changes touch: those of the removed paths, the
    /// written files and the parsed manifests. `None` when a removed path holds asset folders
    /// (`projects`, a project, its `assets`): the full refresh runs then.
    fn folders(&self) -> Option<HashSet<String>> {
        let projects = path_key("projects");
        let above = |key: &String| {
            folder_key_of(key).is_none()
                && (*key == projects || key.starts_with(&format!("{projects}/")))
        };
        if self.removed.iter().any(above) {
            return None;
        }
        Some(
            self.removed
                .iter()
                .chain(self.rows.iter().map(|r| &r.key))
                .filter_map(|key| folder_key_of(key))
                .chain(self.parsed.iter().map(folder_key))
                .collect(),
        )
    }
}

/// While it lives, a reconcile or a cold rebuild is running: `apply_events` logs what it
/// writes. Dropping it (the run ended, either way) stops the log.
struct ColdLog<'a>(&'a Mutex<Option<Vec<StoreChanges>>>);

impl Drop for ColdLog<'_> {
    fn drop(&mut self) {
        *lock(self.0) = None;
    }
}

/// Runs one reconcile or cold rebuild under the scan lock. `scan` holds the previous whole
/// scan's start, and gets this one's when this one covers the whole workspace: a scoped run
/// (a parked re-check, a path rescan) never moves it, so the 2-second rule still covers files
/// written just before the last whole scan.
pub(super) async fn run(
    index: &Index,
    scan: &mut Option<i64>,
    scope: Scope,
    order: ReconcileOrder,
    mode: Mode,
) -> Result<ReconcileReport, IndexError> {
    let started = filetime_now(index.clock.as_ref());
    let whole = scope == Scope::All;
    let mut report = ReconcileReport::default();
    let (stable, fat) = volume_facts(index).await?;
    *lock(&index.cold_log) = Some(Vec::new());
    let _log = ColdLog(&index.cold_log);

    let (rows, known) = match mode {
        Mode::Cold => (HashMap::new(), HashSet::new()),
        Mode::Warm => {
            let scope = scope.clone();
            index
                .db
                .call(move |conn| {
                    let rows = load_rows(conn, &scope).map_err(|e| sql(&e))?;
                    let known = load_manifests(conn).map_err(|e| sql(&e))?;
                    Ok((rows, known))
                })
                .await?
        }
    };
    let rows = Arc::new(rows);

    let (files, conflicts, prefixes) = {
        let (root, scope, closed) = (index.root.clone(), scope.clone(), index.closed.clone());
        let probe = index.probe.clone();
        let diagnostics = index.diagnostics();
        blocking(move || walk(&root, &scope, probe.as_ref(), &closed, &diagnostics))
            .await?
            .map_err(|e| IndexError::Io(format!("the workspace can't be listed: {e}")))?
    };
    invalid_names(index, &files, &mut report);

    let mut judge = Judge {
        probe: index.probe.clone(),
        stable,
        fat,
        prev_scan: if mode == Mode::Cold { None } else { *scan },
        rows: rows.clone(),
        known: Arc::new(known),
        trusted: Arc::new(HashMap::new()),
        recorded: Arc::new(HashMap::new()),
        diagnostics: index.diagnostics(),
    };

    let (first, rest): (Vec<Walked>, Vec<Walked>) = match order {
        ReconcileOrder::ManifestsFirst => files
            .into_iter()
            .partition(|w| w.kind == FileKind::Manifest),
        ReconcileOrder::AsWalked => (Vec::new(), files),
    };

    // Manifests first: looked at, and (warm) written, before any other file.
    let mut manifests = look(index, Arc::new(clone_judge(&judge)), first, &mut report).await?;
    match mode {
        Mode::Warm => {
            let (rows, parsed) = (
                std::mem::take(&mut manifests.rows),
                std::mem::take(&mut manifests.parsed),
            );
            let scope = scope.clone();
            let root = index.root.clone();
            let recorded = index
                .db
                .call(move |conn| {
                    if !rows.is_empty() {
                        let tx = conn.transaction().map_err(|e| sql(&e))?;
                        write_rows(&tx, &rows, &parsed, None, true, StaleUpkeep::Each)
                            .map_err(|e| sql(&e))?;
                        refresh_repairs(&tx, &root).map_err(|e| sql(&e))?;
                        tx.commit().map_err(|e| sql(&e))?;
                    }
                    load_recorded(conn, &scope).map_err(|e| sql(&e))
                })
                .await?;
            judge.recorded = Arc::new(recorded);
        }
        Mode::Cold => {
            let mut trusted = HashMap::new();
            for p in &manifests.parsed {
                for e in p.fields.iter().flat_map(|f| &f.expected) {
                    if let Some(sha) = &e.sha256 {
                        trusted.insert(e.key.clone(), sha.clone());
                    }
                }
            }
            judge.trusted = Arc::new(trusted);
        }
    }

    let others = look(index, Arc::new(judge), rest, &mut report).await?;

    let mut present = manifests.present;
    present.extend(others.present);
    let mut gone: Vec<DbFile> = rows
        .values()
        .filter(|r| in_scope(&r.key, prefixes.as_deref()) && !present.contains(&r.key))
        .cloned()
        .collect();

    let mut rows_all = manifests.rows;
    let mut parsed_all = manifests.parsed;
    rows_all.extend(others.rows);
    parsed_all.extend(others.parsed);
    let redirects = others.redirects.or(manifests.redirects);
    let cold_log = index.cold_log.clone();
    let seen = present;
    let elsewhere = match mode {
        Mode::Cold => runs_elsewhere(index, &parsed_all).await?,
        Mode::Warm => HashSet::new(),
    };
    // What the looks didn't find: rows not yet `missing`, and in a cold rebuild (which starts
    // without any) the files the manifests expect.
    let unseen: Vec<String> = match mode {
        Mode::Warm => gone
            .iter()
            .filter(|r| r.state != FileState::Missing)
            .map(|r| r.path.clone())
            .collect(),
        Mode::Cold => parsed_all
            .iter()
            .flat_map(|p| p.fields.iter().flat_map(|f| &f.expected))
            .filter(|e| e.tracked && !seen.contains(&e.key) && !elsewhere.contains(&e.key))
            .map(|e| e.path.clone())
            .collect(),
    };
    let unseen: Vec<WsPath> = unseen.into_iter().map(WsPath::from_disk).collect();
    let given_up: HashSet<String> = lock(&index.parked)
        .iter()
        .filter(|(_, entry)| entry.retries >= PARKED_RETRIES)
        .map(|(key, _)| key.clone())
        .collect();
    let (root, probe) = (index.root.clone(), index.probe.clone());
    let kept = blocking(move || {
        let kept = not_gone(&root, probe.as_ref(), unseen, &given_up);
        // After the last look at the disk: every file looks gone in a workspace folder that is
        // missing, whatever the scope and the mode, so nothing of this run is written then.
        workspace_folder(&root).map(|()| kept)
    })
    .await?
    .map_err(|e| {
        IndexError::Io(format!(
            "the workspace folder is missing (deleted, moved, or on an unplugged drive): {e}"
        ))
    })?;
    for path in &kept {
        park(index, path, &mut report);
    }
    let kept: HashSet<String> = kept.iter().map(|p| path_key(p.as_str())).collect();
    gone.retain(|r| !kept.contains(&r.key));
    let root = index.root.clone();
    let conflict_scope = prefixes.clone();
    let removals = index
        .db
        .call(move |conn| {
            let tx = conn.transaction().map_err(|e| sql(&e))?;
            write_conflicts(&tx, &conflicts, conflict_scope.as_deref()).map_err(|e| sql(&e))?;
            // Taken on the actor, so every store change written before this job is in it; a
            // later one is written after the run commits.
            let logged = lock(&cold_log).take().unwrap_or_default();
            let replay = match mode {
                Mode::Cold => logged,
                Mode::Warm => {
                    // The walk's conflict copies are written whole, not compared and set as
                    // file rows are: a removal the store applied while the walk ran is applied
                    // to them once more, so a copy the store moved away isn't put back.
                    for key in logged.iter().flat_map(|c| &c.removed) {
                        tx.execute(
                            &format!("DELETE FROM conflicts WHERE {UNDER}"),
                            params![key],
                        )
                        .map_err(|e| sql(&e))?;
                    }
                    Vec::new()
                }
            };
            let done = finish(
                &tx,
                mode,
                &rows_all,
                &parsed_all,
                redirects.as_deref(),
                &gone,
                &seen,
                &kept,
                &elsewhere,
                &replay,
                whole.then_some(started),
            )
            .map_err(|e| sql(&e))?;
            if mode == Mode::Cold || !rows_all.is_empty() || !gone.is_empty() || !replay.is_empty()
            {
                refresh_repairs(&tx, &root).map_err(|e| sql(&e))?;
            }
            tx.commit().map_err(|e| sql(&e))?;
            Ok(done)
        })
        .await?;
    (report.removed, report.missing) = removals;
    // What is settled as gone needs no re-check.
    for path in report.removed.iter().chain(&report.missing) {
        lock(&index.parked).remove(&path_key(path.as_str()));
    }
    report.removed.sort();
    report.missing.sort();
    report.changed.sort();
    report.parked.sort();
    report.cloud_only.sort();
    report.needs_repair.sort();
    report.invalid_names.sort();
    if whole {
        *scan = Some(started);
    }
    Ok(report)
}

/// Names in `report.invalid_names` the walked files whose path `WsPath` refuses (a reserved
/// Windows name such as `COM0.png` or `CONIN$`, or a path over the budget; Appendix E),
/// logging each file once per index. They are indexed like any other file.
fn invalid_names(index: &Index, files: &[Walked], report: &mut ReconcileReport) {
    for w in files {
        if check_rel_path(w.rel.as_str()).is_ok() {
            continue;
        }
        report.invalid_names.push(w.rel.clone());
        if lock(&index.invalid_logged).insert(w.key.clone()) {
            tracing::info!(path = %w.rel, "a file has a name LILITH can't sign off or rename; rename it outside LILITH, or trash its asset");
        }
    }
}

/// The run's last transaction: a cold rebuild clears the tables, writes every row (asset rows
/// with their `expected` files, then the files), then replays the store's changes that landed
/// while it ran (`replay`), then gives every file the suite still expects that the walk didn't
/// find (`seen`: present or parked) a `missing` row with its recorded SHA-256, except the files of
/// open runs whose folder isn't on this machine (`elsewhere`, ruling P2b-R28); one that isn't gone
/// (`kept`) gets an unverified `ok` row until its re-check; a warm one writes
/// its rows compare-and-set and settles the rows of files that are gone (`missing` when the suite
/// still expects them, else deleted). A cold rebuild derives every asset row's `stale` once its
/// rows and the replayed changes are in; a warm one, each row's as it writes it. Then the whole
/// scan's start, if it was one. Returns (removed, missing).
#[allow(
    clippy::too_many_arguments,
    reason = "one transaction's inputs; the cold rebuild's walk set joined Task 10's list"
)]
fn finish(
    tx: &Transaction<'_>,
    mode: Mode,
    rows: &[(DbFile, Option<DbFile>)],
    parsed: &[Parsed],
    redirects: Option<&[(Name, Name)]>,
    gone: &[DbFile],
    seen: &HashSet<String>,
    kept: &HashSet<String>,
    elsewhere: &HashSet<String>,
    replay: &[StoreChanges],
    scan_start: Option<i64>,
) -> rusqlite::Result<(Vec<WsPath>, Vec<WsPath>)> {
    let (mut removed, mut missing) = (Vec::new(), Vec::new());
    if mode == Mode::Cold {
        tx.execute_batch(
            "DELETE FROM files; DELETE FROM assets; DELETE FROM assets_fts;
             DELETE FROM asset_tags; DELETE FROM take_marks;
             DELETE FROM edges; DELETE FROM expected; DELETE FROM redirects;",
        )?;
        write_rows(tx, rows, parsed, redirects, false, StaleUpkeep::AfterAll)?;
        for changes in replay {
            store_changes(tx, changes, StaleUpkeep::AfterAll)?;
        }
        derive_all_stale(tx)?;
        // A recorded file that vanished while no core watched stays listed (Appendix E,
        // ARCH-079 and CORE-038): it was never seen gone, but the manifest still expects it.
        let absent: Vec<(String, String)> = tx
            .prepare(
                "SELECT e.key, e.path FROM expected e WHERE e.tracked = 1
                 AND NOT EXISTS (SELECT 1 FROM files f WHERE f.key = e.key) ORDER BY e.key",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (key, path) in absent {
            if seen.contains(&key) || elsewhere.contains(&key) {
                continue;
            }
            let kind = kind_of(&WsPath::from_disk(path.clone())).as_str();
            let state = if kept.contains(&key) {
                FileState::Ok
            } else {
                FileState::Missing
            };
            tx.execute(
                "INSERT INTO files (key, path, project, asset_id, size, last_write, change_time,
                     file_id, volume_serial, attributes, sha256, state, verified, kind)
                 SELECT key, path, project, asset_id, 0, 0, NULL, NULL, 0, 0, sha256, ?3, ?4, ?2
                 FROM expected WHERE key = ?1",
                params![key, kind, state.as_str(), state == FileState::Missing],
            )?;
            if state == FileState::Missing {
                missing.push(WsPath::from_disk(path));
            }
        }
    } else {
        write_rows(tx, rows, parsed, redirects, true, StaleUpkeep::Each)?;
        for old in gone {
            if !unchanged_since(tx, &old.key, Some(old))? {
                continue;
            }
            if tracked(tx, &old.key, &old.path)? {
                if old.state != FileState::Missing {
                    tx.execute(
                        "UPDATE files SET state = 'missing' WHERE key = ?1",
                        params![old.key],
                    )?;
                    missing.push(WsPath::from_disk(old.path.clone()));
                }
            } else {
                tx.execute("DELETE FROM files WHERE key = ?1", params![old.key])?;
                removed.push(WsPath::from_disk(old.path.clone()));
            }
        }
        drop_redirects_if_gone(tx, StaleUpkeep::Each)?;
    }
    if let Some(started) = scan_start {
        tx.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('scan_start', ?1)",
            params![started],
        )?;
        // Only a cold rebuild that commits marks the index built (`Index::needs_rebuild`).
        if mode == Mode::Cold {
            tx.execute(
                "INSERT OR REPLACE INTO meta (key, value) VALUES ('rebuilt', ?1)",
                params![started],
            )?;
        }
    }
    Ok((removed, missing))
}

/// The walk's conflict copies replace the `conflicts` rows in its scope (`None`: all of them).
fn write_conflicts(
    tx: &Transaction<'_>,
    found: &[String],
    prefixes: Option<&[String]>,
) -> rusqlite::Result<()> {
    match prefixes {
        None => {
            tx.execute("DELETE FROM conflicts", [])?;
        }
        Some(prefixes) => {
            for prefix in prefixes {
                tx.execute(
                    &format!("DELETE FROM conflicts WHERE {UNDER}"),
                    params![prefix],
                )?;
            }
        }
    }
    for path in found {
        tx.prepare_cached("INSERT OR REPLACE INTO conflicts (key, path) VALUES (?1, ?2)")?
            .execute(params![path_key(path), path])?;
    }
    Ok(())
}

/// Writes the store's `changes` and refreshes the repairs they can change: only the asset
/// folders they touched, and the rows whose `repair` reads theirs (CORE-154).
fn write_store_changes(
    tx: &Transaction<'_>,
    root: &Path,
    changes: &StoreChanges,
) -> rusqlite::Result<()> {
    let folders = changes.folders();
    let mut before = Near::default();
    if let Some(folders) = &folders {
        before.add_folders(tx, folders)?;
    }
    store_changes(tx, changes, StaleUpkeep::Each)?;
    if !changes.parsed.is_empty() || !changes.removed.is_empty() {
        match &folders {
            Some(folders) => refresh_repairs_near(tx, root, before, folders)?,
            None => refresh_repairs(tx, root)?,
        }
    }
    Ok(())
}

/// The store's changes in one transaction: removals (with everything under them, conflict
/// copies included), then rows, then asset rows (their derived `stale` kept as `upkeep` says),
/// then the redirects when the redirects file's row was written or removed.
fn store_changes(
    tx: &Transaction<'_>,
    changes: &StoreChanges,
    upkeep: StaleUpkeep,
) -> rusqlite::Result<()> {
    let StoreChanges {
        removed,
        rows,
        parsed,
        redirects,
    } = changes;
    for key in removed {
        tx.execute(&format!("DELETE FROM files WHERE {UNDER}"), params![key])?;
        tx.execute(
            &format!("DELETE FROM conflicts WHERE {UNDER}"),
            params![key],
        )?;
        delete_assets_under(tx, key)?;
    }
    for row in rows {
        upsert_file(tx, row)?;
    }
    for p in parsed {
        upsert_asset(tx, p, upkeep)?;
    }
    if let Some(redirects) = redirects {
        write_redirects(tx, redirects, upkeep)?;
    } else if !removed.is_empty() {
        drop_redirects_if_gone(tx, upkeep)?;
    }
    Ok(())
}

fn clone_judge(j: &Judge) -> Judge {
    Judge {
        probe: j.probe.clone(),
        stable: j.stable,
        fat: j.fat,
        prev_scan: j.prev_scan,
        rows: j.rows.clone(),
        known: j.known.clone(),
        trusted: j.trusted.clone(),
        recorded: j.recorded.clone(),
        diagnostics: j.diagnostics.clone(),
    }
}

// ---------------------------------------------------------------------------------------------
// The store's change events (ChangeSink).
// ---------------------------------------------------------------------------------------------

/// Applies the store's changes: written files take the store's hash and identity as they are;
/// a manifest is parsed; a removal (always the suite's own move, never `missing`) deletes the
/// rows of the path and everything under it, and the asset rows whose manifest went with it.
/// An event without an identity reconciles its path.
pub(super) async fn apply_events(index: &Index, events: &[StoreEvent]) -> Result<(), IndexError> {
    let mut rows: Vec<DbFile> = Vec::new();
    let mut removed: Vec<String> = Vec::new();
    let mut rescan: Vec<WsPath> = Vec::new();
    for e in events {
        if let ChangeKind::MovedFrom(old) = &e.kind {
            removed.push(path_key(old.as_str()));
        }
        match (&e.kind, &e.identity) {
            (ChangeKind::Removed, _) => removed.push(path_key(e.path.as_str())),
            (_, Some(id)) if id.attributes & FILE_ATTRIBUTE_DIRECTORY == 0 => {
                let verified = e.sha256.is_some();
                rows.push(DbFile::new(
                    &e.path,
                    id,
                    e.sha256.clone(),
                    FileState::Ok,
                    verified,
                ));
            }
            _ => rescan.push(e.path.clone()),
        }
    }
    // Manifests the store wrote are read once more to parse them (never hashed again).
    let root = index.root.clone();
    let probe = index.probe.clone();
    let manifests: Vec<(WsPath, i64)> = rows
        .iter()
        .map(|r| WsPath::from_disk(r.path.clone()))
        .zip(rows.iter().map(|r| r.last_write))
        .filter(|(p, _)| kind_of(p) == FileKind::Manifest)
        .collect();
    // A manifest whose bytes can't be read again (error 32 or 33: an antivirus scan or a sync
    // client holding the new file) isn't recorded as indexed: its row is left out of this
    // change and the scoped rescan below reads it, parking a held read and retrying it as the
    // walk does. Bytes read that don't parse are a `Parsed` with no fields, as before.
    let (parsed, unread): (Vec<Parsed>, Vec<(WsPath, std::io::Error)>) = if manifests.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        blocking(move || {
            let mut parsed = Vec::new();
            let mut unread = Vec::new();
            for (rel, last_write) in manifests
                .into_iter()
                .filter(|(rel, _)| is_folder_manifest(&root, rel))
            {
                let read = probe.open_read(&rel.abs(&root)).and_then(|mut file| {
                    let mut bytes = Vec::new();
                    file.read_to_end(&mut bytes).map(|_| bytes)
                });
                match read {
                    Ok(bytes) => parsed.extend(parse_manifest(&rel, &bytes, last_write)),
                    Err(e) => unread.push((rel, e)),
                }
            }
            (parsed, unread)
        })
        .await?
    };
    for (rel, error) in unread {
        tracing::info!(path = %rel, error = %error, "a manifest the store wrote can't be read again; the rescan retries it");
        let key = path_key(rel.as_str());
        rows.retain(|r| r.key != key);
        rescan.push(rel);
    }
    // The redirects file the store wrote is read once more for its entries; one that can't be
    // read again is left to the rescan, as a manifest is.
    let redirects = match rows.iter().find(|r| r.key == redirects_key()) {
        None => None,
        Some(row) => {
            let rel = WsPath::from_disk(row.path.clone());
            let abs = rel.abs(&index.root);
            let probe = index.probe.clone();
            let read = blocking(move || {
                probe.open_read(&abs).and_then(|mut file| {
                    let mut bytes = Vec::new();
                    file.read_to_end(&mut bytes).map(|_| bytes)
                })
            })
            .await?;
            match read {
                Ok(bytes) => Some(followed_redirects(Some(&bytes), &index.diagnostics())),
                Err(error) => {
                    tracing::info!(path = %rel, error = %error, "the redirects file the store wrote can't be read again; the rescan retries it");
                    rows.retain(|r| r.key != redirects_key());
                    rescan.push(rel);
                    None
                }
            }
        }
    };
    for p in &parsed {
        let key = path_key(p.manifest.as_str());
        if let Some(row) = rows.iter_mut().find(|r| r.key == key) {
            row.state = if p.needs_repair {
                FileState::NeedsRepair
            } else {
                FileState::Ok
            };
        }
    }
    if !rows.is_empty() || !removed.is_empty() {
        let root = index.root.clone();
        let changes = StoreChanges {
            removed,
            rows,
            parsed,
            redirects,
        };
        // Logged before it is written: a cold rebuild that commits after this write replays it,
        // and one that commits before it is followed by it.
        if let Some(log) = lock(&index.cold_log).as_mut() {
            log.push(changes.clone());
        }
        index
            .db
            .call(move |conn| {
                let tx = conn.transaction().map_err(|e| sql(&e))?;
                write_store_changes(&tx, &root, &changes).map_err(|e| sql(&e))?;
                tx.commit().map_err(|e| sql(&e))
            })
            .await?;
    }
    if !rescan.is_empty() {
        index
            .reconcile_ordered(Scope::Paths(rescan), ReconcileOrder::AsWalked)
            .await?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Verification.
// ---------------------------------------------------------------------------------------------

/// [`Index::verify_pending`], under the scan lock. It examines at most `max_files` unverified
/// rows, in key order from where the last call stopped (wrapping round at the end), so a file
/// already reported (skipped until it changes) never starves the others; every examined row
/// counts, read or not. When it writes the redirects file's row, the redirects are taken from
/// the bytes it read, in the same transaction (a later reconcile finds the file unchanged).
pub(super) async fn verify(index: &Index, max_files: usize) -> Result<Vec<Mismatch>, IndexError> {
    if max_files == 0 {
        return Ok(Vec::new());
    }
    let from = lock(&index.verify_from).clone();
    let limit = i64::try_from(max_files).unwrap_or(i64::MAX);
    let pending: Vec<(DbFile, Option<String>)> = index
        .db
        .call(move |conn| {
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT {}, e.sha256 FROM files f LEFT JOIN expected e ON e.key = f.key
                     WHERE f.verified = 0 AND f.state NOT IN ('cloud_only', 'missing')
                       AND f.key > ?1
                     ORDER BY f.key LIMIT ?2",
                    FILE_COLUMNS
                        .split(", ")
                        .map(|c| format!("f.{c}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
                .map_err(|e| sql(&e))?;
            stmt.query_map(params![from, limit], |r| {
                Ok((db_file(r)?, r.get::<_, Option<String>>(11)?))
            })
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
            .map_err(|e| sql(&e))
        })
        .await?;
    // A short batch reached the end: the next call starts from the first row again.
    *lock(&index.verify_from) = if pending.len() < max_files {
        String::new()
    } else {
        pending
            .last()
            .map(|(row, _)| row.key.clone())
            .unwrap_or_default()
    };
    if pending.is_empty() {
        return Ok(Vec::new());
    }
    let (_, fat) = volume_facts(index).await?;
    // A file already reported is hashed again only once it changes.
    let mismatched = lock(&index.mismatched).clone();

    let (probe, root, closed) = (
        index.probe.clone(),
        index.root.clone(),
        index.closed.clone(),
    );
    let checked = blocking(move || {
        let mut out = Vec::new();
        for (row, recorded) in pending {
            if closed.load(Ordering::Relaxed) {
                break;
            }
            let rel = WsPath::from_disk(row.path.clone());
            let abs = rel.abs(&root);
            let Ok(id) = probe.identity(&abs) else {
                continue;
            };
            if id.is_cloud_placeholder()
                || mismatched.get(&row.key) == Some(&(id.size, id.last_write, id.change_time))
            {
                continue;
            }
            // The redirects file's bytes are kept: the redirects are taken from them with the row.
            let keep = row.key == redirects_key();
            match read_stable(probe.as_ref(), &abs, &id, keep, !fat) {
                Ok(read) => out.push((row, recorded, read)),
                Err(ReadFail::Other(e)) => {
                    tracing::debug!(path = %rel, error = %e, "a file can't be verified now");
                }
                Err(_) => {}
            }
        }
        out
    })
    .await?;

    let mut mismatches = Vec::new();
    let mut updates: Vec<(DbFile, Option<DbFile>)> = Vec::new();
    let mut redirects = None;
    for (row, recorded, read) in checked {
        // The manifest's hash first (a row whose content differs from it stays unverified until
        // the watcher decides); else the hash the row was given.
        let trusted = recorded.or_else(|| row.sha256.clone());
        let matches = |want: &str| read.sha256 == want || read.lfs.as_deref() == Some(want);
        match trusted.as_deref() {
            Some(want) if !matches(want) => {
                lock(&index.mismatched).insert(
                    row.key.clone(),
                    (
                        read.after.size,
                        read.after.last_write,
                        read.after.change_time,
                    ),
                );
                mismatches.push(Mismatch {
                    path: WsPath::from_disk(row.path.clone()),
                    sha256: read.lfs.clone().unwrap_or_else(|| read.sha256.clone()),
                    recorded: want.to_string(),
                    lfs: read.lfs.is_some(),
                    identity: read.after,
                });
            }
            _ => {
                let (sha, state) = match (&read.lfs, trusted.as_deref()) {
                    (Some(oid), Some(want)) if oid == want => (oid.clone(), FileState::NotFetched),
                    (Some(oid), None) => (oid.clone(), FileState::NotFetched),
                    _ => (read.sha256.clone(), row.state),
                };
                let new = DbFile::new(
                    &WsPath::from_disk(row.path.clone()),
                    &read.after,
                    Some(sha),
                    state,
                    true,
                );
                if row.key == redirects_key() {
                    redirects = Some(followed_redirects(
                        read.bytes.as_deref(),
                        &index.diagnostics(),
                    ));
                }
                updates.push((new, Some(row)));
            }
        }
    }
    if !updates.is_empty() {
        index
            .db
            .call(move |conn| {
                let tx = conn.transaction().map_err(|e| sql(&e))?;
                write_rows(
                    &tx,
                    &updates,
                    &[],
                    redirects.as_deref(),
                    true,
                    StaleUpkeep::Each,
                )
                .map_err(|e| sql(&e))?;
                tx.commit().map_err(|e| sql(&e))
            })
            .await?;
    }
    Ok(mismatches)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(rel: &str) -> WsPath {
        WsPath::parse(rel).unwrap()
    }

    #[test] // spec: CORE-041
    fn skips_store_names_and_private_folders() {
        assert!(skip_folder(".git", false));
        assert!(skip_folder(".GIT", true));
        assert!(skip_folder(".lilith", true));
        assert!(!skip_folder(".lilith", false));
        assert!(skip_folder(".Trash", true));
        assert!(skip_file(".a.png.lil-tmp-1-2"));
        assert!(skip_file(".a.png.lil-bak-1-2"));
        assert!(skip_file("a.png.lil-conflict-20270101T000000Z"));
        assert!(!skip_file("a.png.lil-tmp-1-2"), "a temp name is a dot-file");
        assert!(!skip_file("a.png"));
        // Ruling P2b-R32: OS metadata files are never indexed.
        for name in ["Thumbs.db", "desktop.ini", ".DS_Store", "THUMBS.DB"] {
            assert!(skip_file(name), "{name}");
        }
        assert!(skipped_path("projects/p/assets/a/v1.0.0/Thumbs.db"));
        assert!(!skip_file("Thumbs.db.png"));
        assert!(skipped_path(".trash/x"));
        assert!(skipped_path("projects/.git/x"));
        assert!(!skipped_path("projects/p/x"));
    }

    #[test] // spec: CORE-041
    fn reconcile_skips_both_workspace_folders() {
        use lil_platform::names::{LEGACY_WORKSPACE_DIR, WORKSPACE_DIR};
        for name in [WORKSPACE_DIR, LEGACY_WORKSPACE_DIR] {
            assert!(skip_folder(name, true), "{name}");
            assert!(skip_folder(&name.to_uppercase(), true), "{name}");
            assert!(!skip_folder(name, false), "{name}");
            assert!(skipped_path(&format!("{name}/state.json")), "{name}");
            assert!(
                skipped_path(&format!("{name}/staging/sh_1/a.png")),
                "{name}"
            );
            assert!(!skipped_path(&format!("projects/{name}/a.png")), "{name}");
        }
        // The legacy markers are the store's names too (R4).
        for name in [
            format!(".a.png{LEGACY_TMP_MARKER}1-2"),
            format!(".a.png{LEGACY_BAK_MARKER}1-2"),
            format!("a.png{LEGACY_CONFLICT_MARKER}20270101T000000Z"),
        ] {
            assert!(skip_file(&name), "{name}");
            assert!(skipped_path(&format!("notes/{name}")), "{name}");
        }
    }

    #[test] // spec: CORE-041
    fn scope_prefixes_match_whole_components() {
        let prefixes = vec![path_key("notes/a")];
        assert!(in_scope(&path_key("notes/a"), Some(&prefixes)));
        assert!(in_scope(&path_key("notes/a/b.txt"), Some(&prefixes)));
        assert!(!in_scope(&path_key("notes/ab.txt"), Some(&prefixes)));
        assert!(in_scope("anything", None));
    }

    #[test] // spec: CORE-047, ARCH-079
    fn manifest_folder_is_authoritative() {
        let m = br#"{"asset_id":"crane","project":"p","type":"image","status":"candidate",
            "inputs":[{"ref":"lamp@1.0.0"},{"ref":"style@2"},{"ref":"bad"}],
            "hashes":{"v1.0.0/a.png":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
            "candidate_runs":[{"run_id":"r_20270101_0800","status":"open","files":[{"path":"candidates/r_20270101_0800/c.png","role":"candidate"}]},
                              {"run_id":"r_20270102_0800","status":"open","trashed_utc":"2027-01-03T00:00:00Z","files":[{"path":"candidates/r_20270102_0800/t.png","role":"candidate"}]}]}"#;
        let ok = parse_manifest(&p("projects/p/assets/crane/crane.manifest.json"), m, 0).unwrap();
        assert!(!ok.needs_repair);
        let fields = ok.fields.unwrap();
        assert_eq!(
            fields.edges.len(),
            1,
            "style and unparsable links are no edges"
        );
        assert_eq!(fields.edges[0].to_asset, "lamp");
        let tracked: Vec<(&str, bool)> = fields
            .expected
            .iter()
            .map(|e| (e.path.rsplit('/').next().unwrap(), e.tracked))
            .collect();
        assert!(tracked.contains(&("a.png", true)));
        assert!(tracked.contains(&("c.png", true)));
        assert!(
            tracked.contains(&("t.png", false)),
            "a trashed run isn't expected"
        );

        let copied =
            parse_manifest(&p("projects/p/assets/crane2/crane.manifest.json"), m, 0).unwrap();
        assert!(copied.needs_repair);
        let moved =
            parse_manifest(&p("projects/q/assets/crane/crane.manifest.json"), m, 0).unwrap();
        assert!(moved.needs_repair);
        let broken =
            parse_manifest(&p("projects/p/assets/crane/crane.manifest.json"), b"{", 0).unwrap();
        assert!(broken.needs_repair && broken.fields.is_none());
        let legacy =
            parse_manifest(&p("projects/p/assets/crane/crane.manifest.json"), b"{}", 0).unwrap();
        assert!(
            !legacy.needs_repair,
            "a manifest without asset_id or project doesn't disagree"
        );
    }

    #[test] // spec: CORE-041
    fn filetimes_convert_to_unix_seconds() {
        assert_eq!(
            unix_secs((1_800_000_000 + EPOCH_GAP) * TICKS + 9_999_999),
            1_800_000_000
        );
        assert_eq!(unix_secs(EPOCH_GAP * TICKS), 0);
    }

    /// A parsed manifest in `projects/<project>/assets/<asset_id>/` naming `names` (its folder
    /// when `None`) and holding `uuid`.
    fn manifest_in(
        project: &str,
        asset_id: &str,
        uuid: &str,
        names: Option<(&str, &str)>,
    ) -> Parsed {
        let rel = p(&format!(
            "projects/{project}/assets/{asset_id}/{asset_id}.manifest.json"
        ));
        let (mp, ma) = names.unwrap_or((project, asset_id));
        let m = Manifest::new(mp, ma, "image", uuid);
        let bytes = serde_json::to_vec(m.as_map()).unwrap();
        parse_manifest(&rel, &bytes, 0).unwrap()
    }

    fn change(parsed: Parsed) -> StoreChanges {
        StoreChanges {
            parsed: vec![parsed],
            ..StoreChanges::default()
        }
    }

    type RepairCols = Vec<(String, String, Option<String>, i64)>;

    fn repairs(tx: &Transaction<'_>) -> RepairCols {
        tx.prepare("SELECT project, asset_id, repair, needs_repair FROM assets ORDER BY 1, 2")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    fn uuid(n: usize) -> String {
        format!("00000000-0000-4000-8000-{n:012}")
    }

    #[test] // spec: CORE-154
    fn a_store_change_refreshes_only_the_rows_near_it() {
        let mut conn = super::super::schema::open_memory().unwrap();
        let root = std::env::temp_dir().join("lil-index-near-none");
        let tx = conn.transaction().unwrap();
        // Forty unrelated assets, two folders sharing a creation UUID, and a folder whose
        // manifest names another place (a move).
        for i in 0..40 {
            let asset = format!("prop_{i:02}");
            write_store_changes(
                &tx,
                &root,
                &change(manifest_in("p", &asset, &uuid(i), None)),
            )
            .unwrap();
        }
        let shared = uuid(100);
        write_store_changes(
            &tx,
            &root,
            &change(manifest_in("p", "dup_a", &shared, None)),
        )
        .unwrap();
        write_store_changes(
            &tx,
            &root,
            &change(manifest_in("p", "dup_b", &shared, None)),
        )
        .unwrap();
        write_store_changes(
            &tx,
            &root,
            &change(manifest_in(
                "p",
                "moved",
                &uuid(200),
                Some(("p", "old_place")),
            )),
        )
        .unwrap();
        let before = repairs(&tx);
        refresh_repairs(&tx, &root).unwrap();
        assert_eq!(
            repairs(&tx),
            before,
            "each change left what the full refresh does"
        );
        let dup = |rows: &RepairCols, a: &str| rows.iter().find(|r| r.1 == a).cloned().unwrap();
        assert!(
            dup(&before, "dup_a")
                .2
                .as_deref()
                .is_some_and(|r| r.contains("duplicate")),
            "{before:?}"
        );
        assert!(
            dup(&before, "moved")
                .2
                .as_deref()
                .is_some_and(|r| r.contains("moved")),
            "{before:?}"
        );

        // A keep-like change of one manifest (a new run; here a new creation UUID, so the
        // other folder stops being a duplicate) reads only the rows near it.
        let take = || REPAIR_ROWS_READ.with(|log| std::mem::take(&mut *log.borrow_mut()));
        take();
        write_store_changes(
            &tx,
            &root,
            &change(manifest_in("p", "dup_b", &uuid(300), None)),
        )
        .unwrap();
        assert_eq!(
            take().into_iter().collect::<Vec<_>>(),
            ["p/dup_a", "p/dup_b"],
            "only the changed row and the one sharing its old creation UUID are read"
        );
        let near = repairs(&tx);
        assert_eq!(dup(&near, "dup_a").2, None, "{near:?}");
        assert_eq!(dup(&near, "dup_b").2, None, "{near:?}");
        refresh_repairs(&tx, &root).unwrap();
        assert_eq!(take().len(), 43, "the full refresh reads every row");
        assert_eq!(repairs(&tx), near, "the same result as the full refresh");

        // A file's state set by the watcher refreshes its folder's neighbours alone too.
        let folder = folder_key_of(&path_key("projects/p/assets/moved/moved.manifest.json"));
        assert_eq!(
            folder.as_deref(),
            Some(path_key("projects/p/assets/moved").as_str())
        );
        refresh_repairs_near(
            &tx,
            &root,
            Near::default(),
            &HashSet::from([folder.unwrap()]),
        )
        .unwrap();
        assert_eq!(take().into_iter().collect::<Vec<_>>(), ["p/moved"]);
        assert_eq!(repairs(&tx), near);
        assert_eq!(folder_key_of(&path_key("notes/a.txt")), None);
        assert_eq!(folder_key_of(&path_key("projects/p")), None);
    }

    /// A seeded xorshift64 (the differential probe's steps).
    struct XorShift(u64);

    impl XorShift {
        fn below(&mut self, n: usize) -> usize {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            usize::try_from(x % n as u64).unwrap()
        }
    }

    type AssetCols = Vec<(String, String, Option<String>, Option<String>, i64)>;

    /// Every asset row: its place, creation UUID, `repair` and `needs_repair`.
    fn asset_rows(tx: &Transaction<'_>) -> AssetCols {
        tx.prepare(
            "SELECT project, asset_id, creation_uuid, repair, needs_repair FROM assets
             ORDER BY 1, 2",
        )
        .unwrap()
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
    }

    /// The `files` row of the manifest `rel`, present.
    fn manifest_row(rel: &WsPath) -> DbFile {
        let id = FileIdentity {
            volume_serial: 1,
            file_id: None,
            size: 10,
            last_write: 0,
            change_time: None,
            attributes: 0x20,
        };
        DbFile::new(rel, &id, Some("0".repeat(64)), FileState::Ok, true)
    }

    #[test] // spec: CORE-154
    fn the_incremental_repair_refresh_always_matches_the_full_one() {
        // A differential probe: 60 seeds of 120 random store changes to five asset folders
        // (a manifest written with one of three creation UUIDs, half of them naming another
        // place, a third of those in upper case; a manifest that doesn't parse; a folder
        // removed; the manifest's `files` row set `missing` or back, refreshed as
        // `Index::set_state` refreshes it). After each, the rows the incremental path left
        // must be the full refresh's.
        const FOLDERS: [&str; 5] = ["a0", "a1", "a2", "a3", "a4"];
        let root = std::env::temp_dir().join("lil-index-near-probe-none");
        for seed in 1..=60u64 {
            let mut conn = super::super::schema::open_memory().unwrap();
            let tx = conn.transaction().unwrap();
            let mut rng = XorShift(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            for step in 0..120 {
                let folder = FOLDERS[rng.below(FOLDERS.len())];
                let rel = p(&format!(
                    "projects/p/assets/{folder}/{folder}.manifest.json"
                ));
                let folder_key = path_key(&format!("projects/p/assets/{folder}"));
                match rng.below(4) {
                    0 => {
                        let uuid = uuid(rng.below(3));
                        let names = (rng.below(2) == 0).then(|| {
                            let other = FOLDERS[rng.below(FOLDERS.len())];
                            if rng.below(3) == 0 {
                                ("P".to_string(), other.to_uppercase())
                            } else {
                                ("p".to_string(), other.to_string())
                            }
                        });
                        let parsed = manifest_in(
                            "p",
                            folder,
                            &uuid,
                            names.as_ref().map(|(p, a)| (p.as_str(), a.as_str())),
                        );
                        let changes = StoreChanges {
                            rows: vec![manifest_row(&rel)],
                            parsed: vec![parsed],
                            ..StoreChanges::default()
                        };
                        write_store_changes(&tx, &root, &changes).unwrap();
                    }
                    1 => {
                        let changes = StoreChanges {
                            rows: vec![manifest_row(&rel)],
                            parsed: vec![parse_manifest(&rel, b"{", 0).unwrap()],
                            ..StoreChanges::default()
                        };
                        write_store_changes(&tx, &root, &changes).unwrap();
                    }
                    2 => {
                        let changes = StoreChanges {
                            removed: vec![folder_key.clone()],
                            ..StoreChanges::default()
                        };
                        write_store_changes(&tx, &root, &changes).unwrap();
                    }
                    _ => {
                        let key = path_key(rel.as_str());
                        let Some(row) = current(&tx, &key).unwrap() else {
                            continue;
                        };
                        let next = if row.state == FileState::Missing {
                            FileState::Ok
                        } else {
                            FileState::Missing
                        };
                        tx.execute(
                            "UPDATE files SET state = ?2 WHERE key = ?1",
                            params![key, next.as_str()],
                        )
                        .unwrap();
                        refresh_repairs_near(
                            &tx,
                            &root,
                            Near::default(),
                            &HashSet::from([folder_key.clone()]),
                        )
                        .unwrap();
                    }
                }
                let incremental = asset_rows(&tx);
                refresh_repairs(&tx, &root).unwrap();
                assert_eq!(
                    asset_rows(&tx),
                    incremental,
                    "seed {seed}, step {step}: the incremental refresh differs from the full one"
                );
            }
        }
    }
}
