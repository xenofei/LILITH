//! The index (CORE-014; ARCH-079, ARCH-089, CORE-005, CORE-041, CORE-047): a disposable view of
//! the workspace in `index.db`, which never holds anything only it knows.
//!
//! - [`schema`]: the tables, and the open that removes and recreates a damaged `index.db`;
//! - [`reconcile`]: the walk, the per-file decision (size, last write, FileId, ChangeTime),
//!   stable-snapshot hashing, parked reads, manifests parsed into `assets` and `edges`,
//!   `missing` files, the cold rebuild and the store's change events;
//! - [`query`]: `assets.query`'s keyset paging, filters and facets, and its opaque cursor;
//! - [`repair`]: moved and copied asset folders (CORE-154), from `creation_uuid`.
//!
//! Schema 2 (plan 4b) adds the marks and tile fields of each asset, its tags (`asset_tags`), the
//! takes of every run not trashed (`take_marks`), and each file's `kind` with an index on its
//! SHA-256 (duplicates, CORE-168), and each asset's `repair` with the manifest's own `project`
//! and `asset_id` it is computed from (CORE-154). Schema 5 (plan 4c) adds each asset's counted
//! open region notes and whether it has a counted note (CORE-180). Schema 6 adds each asset's
//! derived `stale` flag (CORE-048, I6), computed from the edges by `reconcile`.
//!
//! One SQLite connection lives on its own thread (`lil-index-<id>`); callers send it jobs and
//! await the answer, as `state` does. Walking and hashing run on blocking threads, never on
//! that thread, so reads go on while a reconcile works. Reconciles, rebuilds and verification
//! run one at a time.
//!
//! The index reads file data only through `probe.open_read`, after the attribute-only
//! `probe.identity` has ruled out a cloud placeholder, so it never downloads one. It never
//! decides that a file is a human edit (CORE-010): [`Index::verify_pending`] reports files
//! whose bytes differ from their manifest's hash, and the watcher decides.

mod query;
mod reconcile;
pub mod repair;
mod schema;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use lil_platform::fs::{FileIdentity, Probe};
use lil_platform::{Clock, Env, SystemClock};
use lil_protocol::ErrorBody;
use lil_protocol::codes::{self, STORE_IO};
use rusqlite::{Connection, OptionalExtension, params};
use tokio::sync::{mpsc, oneshot, watch};

use crate::events::{Op, PlacedSink, panics};
use crate::store::{ChangeSink, StoreEvent, WsPath, path_key};

pub use query::{
    AssetPage, AssetQuery, Choice, CollectionFilter, DeprecatedFilter, FacetCount, Facets, Keyset,
    NotesFilter, SortDir, SortField, TAGS_FACET_MAX, decode_cursor, encode_cursor, query_hash,
};

/// `PRAGMA user_version` of `index.db`: 2 since plan 4b (marks, tags, takes, file kinds, tile
/// fields), 3 since its orphans come from the index (each asset's folder key and recorded runs
/// and versions, and the conflict copies), 4 since a store change refreshes the repairs of the
/// rows near it alone (the indexes on `lower(creation_uuid)` and on the place a manifest names),
/// 5 since plan 4c (each asset's counted open region notes and whether it has a counted note,
/// CORE-180), 6 since each asset's derived `stale` flag and the redirects it follows
/// (CORE-048). An index of another version is removed and rebuilt, never migrated in place (the
/// note columns can only be filled from the manifests, P4c-R34), so a core of either schema
/// never writes into the other's file. A change to what `lil_schema::notes` counts, or to the
/// staleness rule, raises it too: the counts and the flag are stored, not derived at query time.
pub const INDEX_SCHEMA_VERSION: i64 = 6;

/// Paths parked after an unstable or locked read, or while the store replaces the file, at most
/// (beyond that, the next rescan picks them up).
pub const PARKED_MAX: usize = 4096;
/// A parked path still unstable after this many re-checks of the background tick
/// ([`Index::retry_parked_due`]) is logged and left for the next rescan. The tick re-checks a
/// path 1, 2, 4, 8 and 16 s apart, the first 1 s after it was parked: about 31 s in all. A
/// watcher batch's re-check ([`Index::retry_parked`]) doesn't count. A recorded file whose name
/// is still free at the last one is gone, whatever stands beside it.
pub const PARKED_RETRIES: u32 = 5;
/// The jobs that may wait for the index actor.
const QUEUE: usize = 1024;

/// Why an index call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IndexError {
    Sql(String),
    Io(String),
    /// The index's actor has stopped (the workspace closed, or a job panicked).
    ActorGone,
}

impl std::fmt::Display for IndexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IndexError::Sql(why) => write!(f, "the index database failed: {why}"),
            IndexError::Io(why) => f.write_str(why),
            IndexError::ActorGone => f.write_str("the index has stopped"),
        }
    }
}

impl std::error::Error for IndexError {}

impl IndexError {
    /// `store.io` (transient): the index is disposable, so a retry can succeed.
    pub fn to_error(&self, trace_id: &str) -> ErrorBody {
        ErrorBody::new(
            &STORE_IO,
            format!(
                "The workspace index can't answer ({self}); retry with the same idempotency key."
            ),
            trace_id,
        )
    }
}

fn sql(e: &rusqlite::Error) -> IndexError {
    IndexError::Sql(e.to_string())
}

/// What a reconcile looks at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    All,
    /// These files, or these folders with their whole subtrees.
    Paths(Vec<WsPath>),
}

/// A file's state in the index; [`FileState::as_str`] is its wire form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileState {
    Ok,
    /// A git-lfs pointer whose content isn't here (ARCH-085).
    NotFetched,
    /// A cloud placeholder, never read.
    CloudOnly,
    HumanEdit,
    NeedsRepair,
    /// Expected on disk and gone; its last SHA-256 is kept (ARCH-079, CORE-038).
    Missing,
}

impl FileState {
    /// `ok`, `not_fetched`, `cloud_only`, `human_edit`, `needs_repair` or `missing`.
    pub fn as_str(self) -> &'static str {
        match self {
            FileState::Ok => "ok",
            FileState::NotFetched => "not_fetched",
            FileState::CloudOnly => "cloud_only",
            FileState::HumanEdit => "human_edit",
            FileState::NeedsRepair => "needs_repair",
            FileState::Missing => "missing",
        }
    }

    fn parse(s: &str) -> FileState {
        match s {
            "not_fetched" => FileState::NotFetched,
            "cloud_only" => FileState::CloudOnly,
            "human_edit" => FileState::HumanEdit,
            "needs_repair" => FileState::NeedsRepair,
            "missing" => FileState::Missing,
            _ => FileState::Ok,
        }
    }
}

/// What is at an asset folder's place on disk, `projects/<project>/assets/<asset_id>` under
/// `root`, by its attributes alone (`GetFileAttributesW`: no listing of the parent, no handle,
/// case-insensitive, a reparse point not followed). Only [`OnDisk::Absent`] says nothing is
/// there; the ghost clean-up and `asset.accept_move` both fail closed on anything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnDisk {
    /// `NotFound` (a missing parent folder gives it too): confirmed absent.
    Absent,
    Folder,
    /// A file (or another non-folder entry) at the folder's name.
    File,
    /// Any other error (access denied, a name that isn't a workspace path, …), or the whole
    /// workspace folder is missing: unknown.
    Unknown,
}

/// Whether the workspace folder `root` is there now, following a link: the error says why it
/// isn't. Without it nothing can be told of what it holds, and every path in it looks gone.
fn workspace_folder(root: &Path) -> std::io::Result<()> {
    if std::fs::metadata(lil_platform::fs::long_path(root))?.is_dir() {
        Ok(())
    } else {
        Err(std::io::ErrorKind::NotADirectory.into())
    }
}

/// [`OnDisk`] of the asset folder `projects/<project>/assets/<asset_id>` under `root`: unknown
/// while `root` itself is missing.
pub fn asset_folder_on_disk(root: &Path, project: &str, asset_id: &str) -> OnDisk {
    const DIRECTORY: u32 = 0x10;
    let Ok(rel) = WsPath::parse(&format!("projects/{project}/assets/{asset_id}")) else {
        return OnDisk::Unknown;
    };
    match lil_platform::fs::attributes(&rel.abs(root)) {
        Ok(attrs) if attrs & DIRECTORY != 0 => OnDisk::Folder,
        Ok(_) => OnDisk::File,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && workspace_folder(root).is_ok() => {
            OnDisk::Absent
        }
        Err(_) => OnDisk::Unknown,
    }
}

/// What a file is, from its path alone (`watch::reconcile` uses this one too, CORE-010).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileKind {
    /// `projects/<p>/assets/<a>/candidates/<run>/…`
    Candidate,
    /// `projects/<p>/assets/<a>/v<semver>/…`
    Sealed,
    /// `projects/<p>/assets/<a>/work/…`
    Work,
    /// `projects/<p>/assets/<a>/<name>.manifest.json`
    Manifest,
    Other,
}

impl FileKind {
    /// The `files.kind` column: `candidate`, `sealed`, `work`, or `other` (a manifest too).
    pub fn as_str(self) -> &'static str {
        match self {
            FileKind::Candidate => "candidate",
            FileKind::Sealed => "sealed",
            FileKind::Work => "work",
            FileKind::Manifest | FileKind::Other => "other",
        }
    }
}

/// [`Index::orphans_of`]'s orphan run folders: the keys of the `candidates/<run>` folders under
/// `?1`..`?2` (`PROJECTS/<P>/ASSETS/`, whose length in characters is `?3`) holding a file row,
/// whose asset folder has no asset row (no manifest records the run) or one whose manifest
/// parses and has no run of that key. Keys are case-folded, so a project folder renamed only in
/// case compares the same.
const ORPHAN_RUNS: &str = "
    SELECT DISTINCT r.folder FROM (
        SELECT substr(key, 1, ?3 + a - 1) AS asset,
               substr(key, ?3 + a + 12, instr(substr(key, ?3 + a + 12), '/') - 1) AS run,
               substr(key, 1, ?3 + a + 10 + instr(substr(key, ?3 + a + 12), '/')) AS folder
        FROM (SELECT key, instr(substr(key, ?3 + 1), '/') AS a FROM files
              WHERE key >= ?1 AND key < ?2 AND kind = 'candidate' AND state <> 'missing')
    ) r LEFT JOIN assets x ON x.folder_key = r.asset
    WHERE x.folder_key IS NULL
       OR (x.run_keys IS NOT NULL
           AND instr('/' || x.run_keys || '/', '/' || r.run || '/') = 0)";

/// [`Index::orphans_of`]'s orphan versions: the keys of the `v<semver>` folders under `?1`..`?2`
/// (as [`ORPHAN_RUNS`]) holding a `manifest.snapshot.json` row, whose asset folder has no asset
/// row or one whose manifest parses and records neither that `approved_version` nor a run's
/// `signed_off.version` or an override's `overrides_auto_pick.version`.
const ORPHAN_VERSIONS: &str = "
    SELECT DISTINCT substr(s.key, 1, length(s.key) - 23) FROM (
        SELECT key,
               substr(key, 1, ?3 + a - 1) AS asset,
               substr(key, ?3 + a + 2, instr(substr(key, ?3 + a + 1), '/') - 2) AS version,
               substr(key, ?3 + a + 1) AS tail
        FROM (SELECT key, instr(substr(key, ?3 + 1), '/') AS a FROM files
              WHERE key >= ?1 AND key < ?2 AND kind = 'sealed' AND state <> 'missing'
                AND key LIKE '%/MANIFEST.SNAPSHOT.JSON')
    ) s LEFT JOIN assets x ON x.folder_key = s.asset
    WHERE substr(s.tail, instr(s.tail, '/')) = '/MANIFEST.SNAPSHOT.JSON'
      AND (x.folder_key IS NULL
           OR (x.versions IS NOT NULL
               AND instr(',' || x.versions || ',', ',' || s.version || ',') = 0))";

/// The asset folder a path is in: `projects/<p>/assets/<a>/…` → `(p, a)`.
pub(crate) fn asset_of(path: &str) -> Option<(&str, &str)> {
    let mut parts = path.split('/');
    let (Some(projects), Some(project), Some(assets), Some(asset), Some(_)) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return None;
    };
    (projects.eq_ignore_ascii_case("projects") && assets.eq_ignore_ascii_case("assets"))
        .then_some((project, asset))
}

/// [`FileKind`] of `path`, from its components alone (names compare without regard to case).
pub fn kind_of(path: &WsPath) -> FileKind {
    if asset_of(path.as_str()).is_none() {
        return FileKind::Other;
    }
    let parts: Vec<&str> = path.as_str().split('/').collect();
    let fifth = parts[4];
    if parts.len() == 5 {
        return if fifth.to_ascii_lowercase().ends_with(".manifest.json") {
            FileKind::Manifest
        } else {
            FileKind::Other
        };
    }
    if fifth.eq_ignore_ascii_case("candidates") && parts.len() >= 7 {
        FileKind::Candidate
    } else if fifth.eq_ignore_ascii_case("work") {
        FileKind::Work
    } else if fifth
        .strip_prefix(['v', 'V'])
        .is_some_and(|v| v.parse::<lil_schema::Version>().is_ok())
    {
        FileKind::Sealed
    } else {
        FileKind::Other
    }
}

/// One file as the index knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRow {
    pub path: WsPath,
    pub size: u64,
    /// Bare hex: of the bytes, or the manifest's recorded hash until verified; for an LFS
    /// pointer, its `oid`.
    pub sha256: Option<String>,
    pub state: FileState,
    pub identity: Option<FileIdentity>,
}

/// One asset, keyed by its folder (`projects/<project>/assets/<asset_id>/`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetRow {
    pub project: String,
    pub asset_id: String,
    pub asset_type: Option<String>,
    pub status: Option<String>,
    pub version: Option<String>,
    pub approved_version: Option<String>,
    pub manifest: WsPath,
    pub creation_uuid: Option<String>,
    /// The manifest's last write as indexed, in Unix seconds.
    pub updated: i64,
    /// The asset needs repair: the manifest doesn't parse, disagrees with the folder or isn't
    /// named for it (CORE-047), or the folder is moved or shares its creation UUID (CORE-154);
    /// exactly when `repair` is set, except for a folder whose manifest is `missing`.
    pub needs_repair: bool,
    /// The asset's tags as written (by their fold).
    pub tags: Vec<String>,
    /// 0–5; 0 is unrated.
    pub rating: u8,
    /// `red`, `yellow`, `green`, `blue` or `purple`.
    pub label: Option<String>,
    /// Open runs (not trashed).
    pub runs_waiting: u32,
    /// The counted open region notes (CORE-180, P4c-R6; [`lil_schema::notes::open_count`]).
    pub open_notes: u32,
    /// The asset has a counted region note, open or resolved.
    pub notes_any: bool,
    /// The manifest lists a link-external file.
    pub external: bool,
    /// `has_working_doc`.
    pub working_doc: bool,
    /// `{path, sha256, media_kind}`, `path` workspace-relative (P4b-R30).
    pub display: Option<serde_json::Value>,
    /// The newest status-log entry: `{to, by, utc}`.
    pub last_change: Option<serde_json::Value>,
    /// `{kind, from?, to?, other?}` ([`repair::RepairKind`]).
    pub repair: Option<serde_json::Value>,
    /// The manifest's own `project`, as written (`None` when it has none).
    pub manifest_project: Option<String>,
    /// The manifest's own `asset_id`, as written (`None` when it has none).
    pub manifest_asset_id: Option<String>,
    /// The manifest parses, and its `project` and `asset_id` are strings when present (the
    /// other fields keep their last values when it doesn't).
    pub manifest_parses: bool,
    /// Derived from the edges, beside the stored `status` (CORE-048, I6): an `input` names an
    /// older version of an asset this index holds than its `approved_version`, and the asset
    /// doesn't pin that asset.
    pub stale: bool,
}

/// An `edges` row: `from` names `to` as an input (`input`) or a pin (`pinned`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgeRow {
    pub from_project: String,
    pub from_asset: String,
    pub to_project: String,
    pub to_asset: String,
    pub to_version: Option<String>,
    /// `input` or `pinned`.
    pub kind: String,
}

/// What a reconcile did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReconcileReport {
    pub unchanged: usize,
    /// Files whose bytes were read and hashed.
    pub hashed: usize,
    /// Files whose content is new or changed.
    pub changed: Vec<WsPath>,
    /// Rows deleted: files the suite no longer expects that are gone.
    pub removed: Vec<WsPath>,
    /// Expected files that are gone, now `missing`.
    pub missing: Vec<WsPath>,
    pub cloud_only: Vec<WsPath>,
    /// Manifests that don't parse or disagree with their folder.
    pub needs_repair: Vec<WsPath>,
    /// Unstable or locked reads, and files whose name is free only because the store is
    /// replacing them: re-checked later.
    pub parked: Vec<WsPath>,
    /// Files on disk whose path `WsPath` refuses (a reserved Windows name such as `COM0.png`
    /// or `CONIN$`, or a path over the budget; Appendix E): still indexed, but no tool can
    /// sign them off or rename them. Each is logged once per index.
    pub invalid_names: Vec<WsPath>,
}

/// A file whose bytes differ from the hash its manifest records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mismatch {
    pub path: WsPath,
    /// What the file holds now (bare hex; an LFS pointer's `oid`).
    pub sha256: String,
    /// What the manifest records.
    pub recorded: String,
    /// The file is a git-lfs pointer and `sha256` is its `oid` (ARCH-085).
    pub lfs: bool,
    /// The file's identity right after the read (size, last write, ChangeTime, FileId): the
    /// watcher drops the result when the file has changed since, so a stale read never
    /// overrides a newer edit.
    pub identity: FileIdentity,
}

/// In which order a reconcile looks at files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconcileOrder {
    AsWalked,
    /// Every manifest is re-parsed before any other file is looked at, so candidate and sealed
    /// files are judged against the new manifests.
    ManifestsFirst,
}

// ---------------------------------------------------------------------------------------------
// The actor.
// ---------------------------------------------------------------------------------------------

type Job = Box<dyn FnOnce(&mut Connection) + Send>;

/// The connection's thread.
struct Db {
    jobs: Mutex<Option<mpsc::Sender<Job>>>,
    actor: Mutex<Option<JoinHandle<()>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Db {
    fn start(
        mut conn: Connection,
        name: String,
        sink: Arc<Mutex<PlacedSink>>,
    ) -> Result<Db, IndexError> {
        let (jobs, mut inbox) = mpsc::channel::<Job>(QUEUE);
        let actor = std::thread::Builder::new()
            .name(name)
            .spawn(move || {
                while let Some(job) = inbox.blocking_recv() {
                    if let Err(panic) = panics::catch(|| job(&mut conn)) {
                        tracing::error!("the index actor panicked; the index is closed");
                        let diagnostics = lock(&sink).clone();
                        diagnostics.report(
                            &codes::CORE_BUG, Op::of("index.actor"),
                            "The index's database thread panicked, so the index is closed until the workspace opens again",
                            panics::with(panic, serde_json::json!({"thread": "index"})),
                        );
                        return;
                    }
                }
                // Closed as it should be: a good run of the whole actor.
                let diagnostics = lock(&sink).clone();
                diagnostics.passed(&codes::CORE_BUG, Op::of("index.actor"));
            })
            .map_err(|e| IndexError::Io(format!("cannot start the index actor: {e}")))?;
        Ok(Db {
            jobs: Mutex::new(Some(jobs)),
            actor: Mutex::new(Some(actor)),
        })
    }

    async fn call<T, F>(&self, f: F) -> Result<T, IndexError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, IndexError> + Send + 'static,
    {
        let (reply, answer) = oneshot::channel();
        let job: Job = Box::new(move |conn| {
            let _ = reply.send(f(conn));
        });
        let jobs = lock(&self.jobs).clone().ok_or(IndexError::ActorGone)?;
        jobs.send(job).await.map_err(|_| IndexError::ActorGone)?;
        drop(jobs);
        answer.await.map_err(|_| IndexError::ActorGone)?
    }

    fn close(&self) {
        drop(lock(&self.jobs).take());
        let actor = lock(&self.actor).take();
        if let Some(actor) = actor
            && actor.thread().id() != std::thread::current().id()
        {
            let _ = actor.join();
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The index.
// ---------------------------------------------------------------------------------------------

/// A file's (size, last write, ChangeTime) as `verify_pending` saw it.
pub(super) type Seen = (u64, i64, Option<i64>);

/// A parked path, how often the background tick re-checked it, and when (the index clock's
/// monotonic time) its next tick re-check is due.
#[derive(Debug, Clone)]
struct ParkedPath {
    path: WsPath,
    retries: u32,
    due: Duration,
}

/// The gap before a parked path's next tick re-check, after `retries` of them: 1, 2, 4, 8 and
/// 16 s.
fn parked_gap(retries: u32) -> Duration {
    Duration::from_secs(1 << retries.min(PARKED_RETRIES))
}

/// Whether the index can answer reads.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Readiness {
    /// The first reconcile (or cold rebuild) of the whole workspace hasn't finished.
    Pending,
    /// A reconcile or rebuild of the whole workspace has succeeded.
    Ready,
    /// The first one failed, and none has succeeded since: why.
    Failed(String),
}

/// A workspace's index: one connection on its own thread.
pub struct Index {
    root: PathBuf,
    probe: Arc<dyn Probe>,
    clock: Arc<dyn Clock>,
    db: Db,
    path: Option<PathBuf>,
    /// The first reconcile is a cold rebuild (a new, rebuilt or in-memory index).
    cold: bool,
    ready: watch::Sender<Readiness>,
    /// Held by each reconcile, rebuild and verification: the last whole scan's start
    /// (FILETIME).
    scan: tokio::sync::Mutex<Option<i64>>,
    parked: Mutex<BTreeMap<String, ParkedPath>>,
    /// Files `verify_pending` found different, with the (size, last write, ChangeTime) it saw:
    /// not hashed again until one of them changes.
    mismatched: Mutex<HashMap<String, Seen>>,
    /// Where the next `verify_pending` batch starts (a key; empty: from the first row).
    verify_from: Mutex<String>,
    /// While a reconcile or a cold rebuild runs: the store's changes applied meanwhile. A cold
    /// rebuild replays them in its own transaction so none is lost; a reconcile re-applies
    /// their removals to the conflict copies it writes (`None` otherwise).
    cold_log: Arc<Mutex<Option<Vec<reconcile::StoreChanges>>>>,
    /// The keys of the files whose refused names (`ReconcileReport::invalid_names`) are
    /// already in the core log.
    invalid_logged: Mutex<HashSet<String>>,
    /// Given the manifests each reconcile or rebuild found new or changed (`set_manifest_hook`).
    manifest_hook: Mutex<Option<ManifestHook>>,
    closed: Arc<AtomicBool>,
    /// Where the index reports its background failures (QA-106): the workspace's place once
    /// [`Index::with_diagnostics`] sets it; the actor's thread shares it.
    diagnostics: Arc<Mutex<PlacedSink>>,
    /// Why a damaged `index.db` was removed and rebuilt at open, reported once the place is
    /// set.
    rebuilt_because: Option<String>,
}

/// Given, outside the scan lock, the manifests a reconcile or rebuild found new or changed:
/// the workspace names their old trust records' sources (`Store::name_trust_refs`, plan 4c
/// follow-up 3). A whole-workspace run waits for its future before it settles
/// [`Index::ready`], so the read tools see the named records; a scoped run spawns it. The
/// future must never wait on the index or on a lock a caller of the index may hold.
pub type ManifestHook =
    Arc<dyn Fn(Vec<WsPath>) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

impl std::fmt::Debug for Index {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Index")
            .field("root", &self.root)
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl Index {
    /// Opens `index.db` at `path` for the workspace folder `root` (ARCH-089). A damaged or
    /// mismatched file is removed and created afresh; then [`Index::needs_rebuild`] is true.
    ///
    /// # Errors
    /// [`IndexError::Io`] or [`IndexError::Sql`] when the file can't be opened or created.
    pub fn open(path: &Path, root: &Path, probe: Arc<dyn Probe>) -> Result<Index, IndexError> {
        let (conn, fresh) = schema::open_file(path)?;
        let mut index = Index::start(
            conn,
            Some(path.to_path_buf()),
            fresh != schema::Fresh::Kept,
            root,
            probe,
        )?;
        if let schema::Fresh::Damaged(why) = fresh {
            index.rebuilt_because = Some(why);
        }
        Ok(index)
    }

    /// The same schema over SQLite `:memory:`, with no file at all: a read-only workspace's
    /// index (ARCH-028, ARCH-097), cold-rebuilt at open.
    ///
    /// # Errors
    /// [`IndexError::Sql`] when SQLite can't create it.
    pub fn open_in_memory(root: &Path, probe: Arc<dyn Probe>) -> Result<Index, IndexError> {
        let conn = schema::open_memory()?;
        Index::start(conn, None, true, root, probe)
    }

    fn start(
        conn: Connection,
        path: Option<PathBuf>,
        cold: bool,
        root: &Path,
        probe: Arc<dyn Probe>,
    ) -> Result<Index, IndexError> {
        let meta = |key: &str| -> Result<Option<i64>, IndexError> {
            conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
                .optional()
                .map(Option::flatten)
                .map_err(|e| sql(&e))
        };
        let scan_start = meta("scan_start")?;
        // A cold rebuild that never committed (the core stopped while it ran) is done again in
        // full: only a finished one writes `rebuilt`.
        let cold = cold || meta("rebuilt")?.is_none();
        let diagnostics = Arc::new(Mutex::new(PlacedSink::default()));
        let db = Db::start(
            conn,
            format!("lil-index-{}", Env::workspace_hash(root)),
            diagnostics.clone(),
        )?;
        Ok(Index {
            root: root.to_path_buf(),
            probe,
            clock: Arc::new(SystemClock::new()),
            db,
            path,
            cold,
            ready: watch::Sender::new(Readiness::Pending),
            scan: tokio::sync::Mutex::new(scan_start),
            parked: Mutex::new(BTreeMap::new()),
            mismatched: Mutex::new(HashMap::new()),
            verify_from: Mutex::new(String::new()),
            cold_log: Arc::new(Mutex::new(None)),
            invalid_logged: Mutex::new(HashSet::new()),
            manifest_hook: Mutex::new(None),
            closed: Arc::new(AtomicBool::new(false)),
            diagnostics,
            rebuilt_because: None,
        })
    }

    /// This index reporting its background failures at `diagnostics` (the workspace's place,
    /// QA-106). A damaged `index.db` it rebuilt at open is reported now, as
    /// `index.unavailable`.
    #[must_use]
    pub fn with_diagnostics(mut self, diagnostics: PlacedSink) -> Index {
        if let Some(why) = self.rebuilt_because.take() {
            diagnostics.report(
                &codes::INDEX_UNAVAILABLE, Op::of("index.open"),
                &format!("index.db was damaged, so it is removed and rebuilt from the workspace's files: {why}"),
                serde_json::Value::Null,
            );
        } else if self.path.is_some() {
            diagnostics.passed(&codes::INDEX_UNAVAILABLE, Op::of("index.open"));
        }
        *lock(&self.diagnostics) = diagnostics;
        self
    }

    /// A good run of the index's operation `op` (QA-114): `index.unavailable` at its place is
    /// passed, but only by an index over `index.db`. An in-memory index (a read-only
    /// workspace's, or one standing in for an `index.db` that can't be opened) passes nothing:
    /// its runs say nothing of `index.db`.
    pub(crate) fn passed(&self, op: Op<'_>) {
        if self.path.is_some() {
            self.diagnostics().passed(&codes::INDEX_UNAVAILABLE, op);
        }
    }

    /// Where the index reports its background failures ([`Index::with_diagnostics`]).
    pub(crate) fn diagnostics(&self) -> PlacedSink {
        lock(&self.diagnostics).clone()
    }

    /// This index with `clock` as the clock of its scan start times (the 2-second rule), which
    /// are compared with file times: the system clock unless a test fakes both.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Index {
        self.clock = clock;
        self
    }

    /// The `index.db` file; `None` for an in-memory index.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Sets the hook each reconcile and rebuild hands its new or changed manifests to.
    pub fn set_manifest_hook(&self, hook: ManifestHook) {
        *lock(&self.manifest_hook) = Some(hook);
    }

    /// Hands the manifests among `done`'s changed files to the manifest hook, if one is set:
    /// waited for after a whole-workspace run, spawned after a scoped one.
    async fn changed_manifests(&self, done: &Result<ReconcileReport, IndexError>, whole: bool) {
        let Ok(report) = done else {
            return;
        };
        let manifests: Vec<WsPath> = report
            .changed
            .iter()
            .filter(|path| kind_of(path) == FileKind::Manifest)
            .cloned()
            .collect();
        let hook = lock(&self.manifest_hook).clone();
        let Some(hook) = hook.filter(|_| !manifests.is_empty()) else {
            return;
        };
        if whole {
            hook(manifests).await;
        } else {
            tokio::spawn(hook(manifests));
        }
    }

    /// Whether the first reconcile must be a cold rebuild: the index is new, was rebuilt at
    /// open, lives in memory, or no cold rebuild of it ever finished.
    pub fn needs_rebuild(&self) -> bool {
        self.cold
    }

    /// Starts [`Index::retry_first`] in the background: the first reconcile, or the cold
    /// rebuild when [`Index::needs_rebuild`]. [`Index::ready`] resolves when it finishes.
    pub fn start_first(self: &Arc<Self>) {
        let index = self.clone();
        tokio::spawn(async move {
            match index.retry_first().await {
                Ok(report) => {
                    tracing::info!(
                        root = %index.root.display(),
                        cold = index.cold,
                        hashed = report.hashed,
                        unchanged = report.unchanged,
                        "the first reconcile finished"
                    );
                    index.passed(Op::of("index.reconcile"));
                }
                Err(e) => {
                    tracing::warn!(root = %index.root.display(), error = %e, "the first reconcile failed; the read tools answer store.io until one succeeds");
                    let diagnostics = index.diagnostics();
                    diagnostics.report(
                        &codes::INDEX_UNAVAILABLE, Op::of("index.reconcile"),
                        &format!("The index's first scan of the workspace failed; it is tried again, and until then lists and searches answer with an error: {e}"),
                        serde_json::Value::Null,
                    );
                }
            }
        });
    }

    /// Runs the first whole-workspace run again: a cold rebuild while the index has never
    /// been built (a new, rebuilt or in-memory index), else a reconcile. The workspace's
    /// background tick calls it while [`Index::failed`].
    ///
    /// # Errors
    /// [`IndexError`] when the run fails.
    pub async fn retry_first(&self) -> Result<ReconcileReport, IndexError> {
        if self.cold && *self.ready.borrow() != Readiness::Ready {
            self.rebuild().await
        } else {
            self.reconcile(Scope::All).await
        }
    }

    /// Whether a cold rebuild of the whole workspace is running now: the thumbnail cache's
    /// clean-up skips its pass meanwhile (APP-038; P4b-R36).
    pub fn rebuilding(&self) -> bool {
        lock(&self.cold_log).is_some()
    }

    /// Whether the first whole-workspace run failed and none has succeeded since.
    pub fn failed(&self) -> bool {
        matches!(*self.ready.borrow(), Readiness::Failed(_))
    }

    /// Records the outcome of a whole-workspace run: a success makes the index ready; a
    /// failure before any success is remembered (a failure after one changes nothing: the
    /// index still holds the last good state).
    fn settle<T>(&self, done: &Result<T, IndexError>) {
        self.ready.send_if_modified(|state| match (done, &*state) {
            (Ok(_), Readiness::Ready) => false,
            (Ok(_), _) => {
                *state = Readiness::Ready;
                true
            }
            (Err(_), Readiness::Ready) => false,
            (Err(e), _) => {
                *state = Readiness::Failed(e.to_string());
                true
            }
        });
    }

    /// Resolves once the first reconcile (of the whole workspace) or cold rebuild has
    /// finished, whether it succeeded or not ([`Index::ready_result`] says which).
    pub async fn ready(&self) {
        let mut ready = self.ready.subscribe();
        let _ = ready.wait_for(|r| *r != Readiness::Pending).await;
    }

    /// [`Index::ready`], then whether a whole-workspace run has succeeded. The read tools
    /// answer `store.io` while it hasn't.
    ///
    /// # Errors
    /// [`IndexError::Io`] naming why the first run failed.
    pub async fn ready_result(&self) -> Result<(), IndexError> {
        let mut ready = self.ready.subscribe();
        let settled = async {
            ready
                .wait_for(|r| *r != Readiness::Pending)
                .await
                .map(|s| s.clone())
                .unwrap_or_else(|_| Readiness::Failed("the index has stopped".to_string()))
        };
        let state = lil_platform::timing::waited("index ready", settled).await;
        match state {
            Readiness::Failed(why) => Err(IndexError::Io(format!(
                "the workspace could not be indexed yet ({why})"
            ))),
            _ => Ok(()),
        }
    }

    /// Stops the actor once its queued jobs have run (a blocking call); later calls are
    /// [`IndexError::ActorGone`] and a running walk stops early.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.db.close();
    }

    /// [`Index::reconcile_ordered`] with [`ReconcileOrder::ManifestsFirst`].
    ///
    /// # Errors
    /// [`IndexError`] when the database fails or the workspace can't be listed.
    pub async fn reconcile(&self, scope: Scope) -> Result<ReconcileReport, IndexError> {
        self.reconcile_ordered(scope, ReconcileOrder::ManifestsFirst)
            .await
    }

    /// Reconciles the files in `scope` with the rows (CORE-041; see [`reconcile`]).
    ///
    /// # Errors
    /// [`IndexError`] when the database fails or the workspace can't be listed.
    pub async fn reconcile_ordered(
        &self,
        scope: Scope,
        order: ReconcileOrder,
    ) -> Result<ReconcileReport, IndexError> {
        let whole = scope == Scope::All;
        let mut scan = self.scan.lock().await;
        let done = reconcile::run(self, &mut scan, scope, order, reconcile::Mode::Warm).await;
        drop(scan);
        self.changed_manifests(&done, whole).await;
        if whole {
            self.settle(&done);
        }
        done
    }

    /// Clears the index and builds it again from the workspace: manifests are parsed, the
    /// hashes they record are trusted (unverified, for [`Index::verify_pending`]), and only
    /// files no manifest records are hashed. Store changes applied while it runs are kept.
    ///
    /// # Errors
    /// [`IndexError`] when the database fails or the workspace can't be listed.
    pub async fn rebuild(&self) -> Result<ReconcileReport, IndexError> {
        let mut scan = self.scan.lock().await;
        let done = reconcile::run(
            self,
            &mut scan,
            Scope::All,
            ReconcileOrder::ManifestsFirst,
            reconcile::Mode::Cold,
        )
        .await;
        drop(scan);
        self.changed_manifests(&done, true).await;
        self.settle(&done);
        done
    }

    /// The keys (`path_key`) of the paths parked now: the watcher drops the reporter of a read
    /// the index has given up on.
    pub(crate) fn parked_keys(&self) -> std::collections::HashSet<String> {
        lock(&self.parked).keys().cloned().collect()
    }

    /// The index clock's monotonic time, which the parked paths' due times are on: the
    /// background tick passes it to [`Index::retry_parked_due`].
    pub fn now(&self) -> Duration {
        self.clock.monotonic()
    }

    /// Whether a parked path's tick re-check is due at `now`.
    pub(crate) fn parked_due(&self, now: Duration) -> bool {
        lock(&self.parked).values().any(|p| p.due <= now)
    }

    /// Re-checks every parked path, as after a watcher batch. It costs nothing of a path's
    /// budget and doesn't move its next tick re-check: only the tick's re-checks
    /// ([`Index::retry_parked_due`]) count, so a path leaves the list within about 31 s.
    ///
    /// # Errors
    /// [`IndexError`] when the database fails.
    pub async fn retry_parked(&self) -> Result<ReconcileReport, IndexError> {
        let paths: Vec<WsPath> = lock(&self.parked)
            .values()
            .map(|p| p.path.clone())
            .collect();
        if paths.is_empty() {
            return Ok(ReconcileReport::default());
        }
        self.reconcile_ordered(Scope::Paths(paths), ReconcileOrder::AsWalked)
            .await
    }

    /// The background tick's re-check: the parked paths whose re-check is due at `now` (the
    /// index clock's monotonic time, [`Index::now`]) are re-checked. One still unstable is due
    /// again 2, 4, 8 or 16 s later (the first was 1 s after parking); after [`PARKED_RETRIES`]
    /// of these it is logged and dropped from the list, and the next rescan finds it by its
    /// changed identity.
    ///
    /// # Errors
    /// [`IndexError`] when the database fails.
    pub async fn retry_parked_due(&self, now: Duration) -> Result<ReconcileReport, IndexError> {
        let paths: Vec<WsPath> = lock(&self.parked)
            .values()
            .filter(|p| p.due <= now)
            .map(|p| p.path.clone())
            .collect();
        if paths.is_empty() {
            return Ok(ReconcileReport::default());
        }
        // Each path's count and next re-check move on before the re-check runs, so a database
        // that fails doesn't keep every path due on every tick (a path parked again keeps
        // them). One past its last re-check leaves the list only after the re-check, which
        // would otherwise park it again as new.
        {
            let mut parked = lock(&self.parked);
            for path in &paths {
                if let Some(entry) = parked.get_mut(&path_key(path.as_str())) {
                    entry.retries += 1;
                    entry.due = now + parked_gap(entry.retries);
                }
            }
        }
        let report = self
            .reconcile_ordered(Scope::Paths(paths.clone()), ReconcileOrder::AsWalked)
            .await?;
        let mut parked = lock(&self.parked);
        for path in paths {
            let key = path_key(path.as_str());
            if parked
                .get(&key)
                .is_some_and(|entry| entry.retries >= PARKED_RETRIES)
            {
                tracing::info!(path = %path, "a file stayed unstable through every re-check; the next rescan looks at it again");
                parked.remove(&key);
            }
        }
        Ok(report)
    }

    /// Hashes up to `max_files` unverified rows (hashes trusted from manifests, or rows the
    /// store reported without one) and returns the files whose bytes differ from the recorded
    /// hash, leaving them unverified. The others become verified.
    ///
    /// # Errors
    /// [`IndexError`] when the database fails.
    pub async fn verify_pending(&self, max_files: usize) -> Result<Vec<Mismatch>, IndexError> {
        let _scan = self.scan.lock().await;
        reconcile::verify(self, max_files).await
    }

    /// One page of assets, the exact total and, with `q.facets`, the facets, read in one
    /// transaction.
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn assets(&self, q: AssetQuery) -> Result<AssetPage, IndexError> {
        self.db
            .call(move |conn| query::page(conn, &q).map_err(|e| sql(&e)))
            .await
    }

    /// The asset in the folder `projects/<project>/assets/<asset_id>/`.
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn asset(
        &self,
        project: &str,
        asset_id: &str,
    ) -> Result<Option<AssetRow>, IndexError> {
        let (project, asset_id) = (project.to_string(), asset_id.to_string());
        self.db
            .call(move |conn| {
                conn.query_row(
                    &format!(
                        "SELECT {} FROM assets a WHERE a.project = ?1 AND a.asset_id = ?2",
                        query::ASSET_COLUMNS
                    ),
                    params![project, asset_id],
                    query::asset_row,
                )
                .optional()
                .map_err(|e| sql(&e))
            })
            .await
    }

    /// The files of an asset folder, by path.
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn files_of(
        &self,
        project: &str,
        asset_id: &str,
    ) -> Result<Vec<FileRow>, IndexError> {
        let (project, asset_id) = (project.to_string(), asset_id.to_string());
        self.db
            .call(move |conn| {
                let mut stmt = conn
                    .prepare(&format!(
                        "SELECT {} FROM files WHERE project = ?1 AND asset_id = ?2 ORDER BY path",
                        reconcile::FILE_COLUMNS
                    ))
                    .map_err(|e| sql(&e))?;
                let rows = stmt
                    .query_map(params![project, asset_id], reconcile::db_file)
                    .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
                    .map_err(|e| sql(&e))?;
                Ok(rows.into_iter().map(reconcile::DbFile::into_row).collect())
            })
            .await
    }

    /// Every asset of `project`, by asset id (`project.status`, the staleness check on
    /// restore).
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn assets_of(&self, project: &str) -> Result<Vec<AssetRow>, IndexError> {
        let project = project.to_string();
        self.db
            .call(move |conn| {
                let mut stmt = conn
                    .prepare(&format!(
                        "SELECT {} FROM assets a WHERE a.project = ?1 ORDER BY a.asset_id",
                        query::ASSET_COLUMNS
                    ))
                    .map_err(|e| sql(&e))?;
                stmt.query_map(params![project], query::asset_row)
                    .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
                    .map_err(|e| sql(&e))
            })
            .await
    }

    /// `project.status`'s orphans of `project` (CORE-038), from the index's rows, not a walk of
    /// the disk: the `candidates/<run>` folders holding an indexed file whose asset's manifest
    /// has no run of that id; the `v<semver>` folders holding an indexed
    /// `manifest.snapshot.json` whose version is neither the manifest's `approved_version` nor a
    /// run's `signed_off.version` or an override's `overrides_auto_pick.version`; and the
    /// conflict copies (`*.lil-conflict-*`) anywhere under `projects/<project>/`. An asset
    /// folder without a manifest records none; one whose manifest doesn't parse is skipped.
    /// Run ids, version folders and the project compare without regard to case, so a project
    /// folder renamed only in case has the same orphans.
    /// Sorted, one path per folder or copy, spelled as indexed.
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn orphans_of(&self, project: &str) -> Result<Vec<WsPath>, IndexError> {
        // Every key under a folder: from `<KEY>/` to the same text with its last `/` raised to
        // `0`, the next character.
        let under = |folder: String| {
            let from = path_key(&format!("{folder}/"));
            let to = format!("{}0", &from[..from.len() - 1]);
            (from, to)
        };
        let (from, to) = under(format!("projects/{project}/assets"));
        // SQLite's `substr` and `instr` count characters.
        let prefix = i64::try_from(from.chars().count()).unwrap_or(i64::MAX);
        let (copies_from, copies_to) = under(format!("projects/{project}"));
        self.db
            .call(move |conn| {
                let mut folders: Vec<String> = Vec::new();
                for query in [ORPHAN_RUNS, ORPHAN_VERSIONS] {
                    let found: Vec<String> = conn
                        .prepare_cached(query)
                        .and_then(|mut stmt| {
                            stmt.query_map(params![from, to, prefix], |r| r.get(0))?
                                .collect::<rusqlite::Result<_>>()
                        })
                        .map_err(|e| sql(&e))?;
                    folders.extend(found);
                }
                // Each orphan folder spelled as the first indexed file under it is.
                let mut orphans = Vec::with_capacity(folders.len());
                let mut spell = conn
                    .prepare_cached(
                        "SELECT path FROM files WHERE key > ?1 || '/' AND key < ?1 || '0'
                         ORDER BY key LIMIT 1",
                    )
                    .map_err(|e| sql(&e))?;
                for folder in folders {
                    let path: String = spell
                        .query_row(params![folder], |r| r.get(0))
                        .map_err(|e| sql(&e))?;
                    let depth = folder.split('/').count();
                    let spelled: Vec<&str> = path.split('/').take(depth).collect();
                    orphans.push(WsPath::from_disk(spelled.join("/")));
                }
                drop(spell);
                let copies: Vec<String> = conn
                    .prepare_cached("SELECT path FROM conflicts WHERE key >= ?1 AND key < ?2")
                    .and_then(|mut stmt| {
                        stmt.query_map(params![copies_from, copies_to], |r| r.get(0))?
                            .collect::<rusqlite::Result<_>>()
                    })
                    .map_err(|e| sql(&e))?;
                orphans.extend(copies.into_iter().map(WsPath::from_disk));
                orphans.sort();
                orphans.dedup();
                Ok(orphans)
            })
            .await
    }

    /// `project.status`'s counts of `project`: its assets by manifest status (`none` for one
    /// whose manifest has no status), and the manifests of those that need repair, by asset id.
    /// Two lean reads, not every column of every asset ([`Index::assets_of`]).
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn status_counts(
        &self,
        project: &str,
    ) -> Result<(BTreeMap<String, u64>, Vec<WsPath>), IndexError> {
        let project = project.to_string();
        self.db
            .call(move |conn| {
                let counts = conn
                    .prepare_cached(
                        "SELECT COALESCE(status, 'none'), COUNT(*) FROM assets
                         WHERE project = ?1 GROUP BY 1",
                    )
                    .and_then(|mut stmt| {
                        stmt.query_map(params![project], |r| {
                            Ok((r.get(0)?, r.get::<_, i64>(1)?.unsigned_abs()))
                        })?
                        .collect::<rusqlite::Result<_>>()
                    })
                    .map_err(|e| sql(&e))?;
                let repair: Vec<String> = conn
                    .prepare_cached(
                        "SELECT manifest FROM assets WHERE project = ?1 AND needs_repair = 1
                         ORDER BY asset_id",
                    )
                    .and_then(|mut stmt| {
                        stmt.query_map(params![project], |r| r.get(0))?
                            .collect::<rusqlite::Result<_>>()
                    })
                    .map_err(|e| sql(&e))?;
                Ok((counts, repair.into_iter().map(WsPath::from_disk).collect()))
            })
            .await
    }

    /// Recomputes every asset's `repair` (and drops the rows of folders a move left behind) as a
    /// reconcile does after a change ([`repair`]); index only.
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn refresh_repairs(&self) -> Result<(), IndexError> {
        let root = self.root.clone();
        self.db
            .call(move |conn| {
                let tx = conn.transaction().map_err(|e| sql(&e))?;
                reconcile::refresh_repairs(&tx, &root).map_err(|e| sql(&e))?;
                tx.commit().map_err(|e| sql(&e))
            })
            .await
    }

    /// Every asset that needs a repair of `kind` (`moved`, `copy`, `duplicate_uuid` or
    /// `invalid`; [`repair`]), workspace-wide, by project and asset id (`project.status`'s
    /// `moved` and `duplicates`, the repair tools).
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn repairs(&self, kinds: &[&str]) -> Result<Vec<AssetRow>, IndexError> {
        let kinds: Vec<String> = kinds.iter().map(|k| (*k).to_string()).collect();
        self.db
            .call(move |conn| {
                let mut stmt = conn
                    .prepare(&format!(
                        "SELECT {} FROM assets a WHERE a.repair IS NOT NULL \
                         ORDER BY a.project, a.asset_id",
                        query::ASSET_COLUMNS
                    ))
                    .map_err(|e| sql(&e))?;
                let rows = stmt
                    .query_map([], query::asset_row)
                    .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
                    .map_err(|e| sql(&e))?;
                Ok(rows
                    .into_iter()
                    .filter(|r| {
                        r.repair
                            .as_ref()
                            .and_then(|v| v.get("kind"))
                            .and_then(serde_json::Value::as_str)
                            .is_some_and(|k| kinds.iter().any(|w| w == k))
                    })
                    .collect())
            })
            .await
    }

    /// How many assets each project has, by project, from one grouped count; a project
    /// without assets isn't listed (`projects.list`).
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn asset_counts(&self) -> Result<BTreeMap<String, u64>, IndexError> {
        self.db
            .call(move |conn| {
                let mut stmt = conn
                    .prepare("SELECT project, COUNT(*) FROM assets GROUP BY project")
                    .map_err(|e| sql(&e))?;
                stmt.query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
                })
                .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
                .map(|rows| {
                    rows.into_iter()
                        .map(|(project, n)| (project, u64::try_from(n).unwrap_or(0)))
                        .collect()
                })
                .map_err(|e| sql(&e))
            })
            .await
    }

    /// The files of `project`'s asset folders whose state is one of `states`, by path.
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn files_in_states(
        &self,
        project: &str,
        states: &[FileState],
    ) -> Result<Vec<FileRow>, IndexError> {
        if states.is_empty() {
            return Ok(Vec::new());
        }
        let project = project.to_string();
        // The wire names are a fixed set of plain words, so they can be written into the SQL.
        let states: Vec<String> = states.iter().map(|s| format!("'{}'", s.as_str())).collect();
        let states = states.join(", ");
        self.db
            .call(move |conn| {
                let mut stmt = conn
                    .prepare(&format!(
                        "SELECT {} FROM files WHERE project = ?1 AND state IN ({states}) \
                         ORDER BY path",
                        reconcile::FILE_COLUMNS
                    ))
                    .map_err(|e| sql(&e))?;
                let rows = stmt
                    .query_map(params![project], reconcile::db_file)
                    .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
                    .map_err(|e| sql(&e))?;
                Ok(rows.into_iter().map(reconcile::DbFile::into_row).collect())
            })
            .await
    }

    /// The row of one file.
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn files_of_path(&self, path: &WsPath) -> Result<Option<FileRow>, IndexError> {
        let key = path_key(path.as_str());
        self.db
            .call(move |conn| {
                conn.query_row(
                    &format!(
                        "SELECT {} FROM files WHERE key = ?1",
                        reconcile::FILE_COLUMNS
                    ),
                    params![key],
                    reconcile::db_file,
                )
                .optional()
                .map(|row| row.map(reconcile::DbFile::into_row))
                .map_err(|e| sql(&e))
            })
            .await
    }

    /// Whether the scan that called `path` missing is still right: its row says `missing`, and
    /// no store write has settled it since. What the verification noted of the file's earlier
    /// content is forgotten then, so the file is verified again when it comes back.
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub(crate) async fn still_missing(&self, path: &WsPath) -> Result<bool, IndexError> {
        let row = self.files_of_path(path).await?;
        let missing = row.is_some_and(|row| row.state == FileState::Missing);
        if missing {
            lock(&self.mismatched).remove(&path_key(path.as_str()));
        }
        Ok(missing)
    }

    /// Every SHA-256 the index's files hold, unverified rows included (a row can stay
    /// unverified indefinitely): what the thumbnail cache's clean-up keeps (APP-038; P4b-R36).
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn file_hashes(&self) -> Result<HashSet<String>, IndexError> {
        self.db
            .call(move |conn| {
                let mut stmt = conn
                    .prepare("SELECT DISTINCT sha256 FROM files WHERE sha256 IS NOT NULL")
                    .map_err(|e| sql(&e))?;
                stmt.query_map([], |r| r.get::<_, String>(0))
                    .and_then(|rows| rows.collect::<rusqlite::Result<HashSet<_>>>())
                    .map_err(|e| sql(&e))
            })
            .await
    }

    /// The manifest of every asset the index holds, by path: what the open step that names old
    /// trust records' sources walks (`Store::name_trust_refs`).
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn manifests(&self) -> Result<Vec<WsPath>, IndexError> {
        self.db
            .call(move |conn| {
                let mut stmt = conn
                    .prepare("SELECT manifest FROM assets ORDER BY manifest")
                    .map_err(|e| sql(&e))?;
                stmt.query_map([], |r| r.get::<_, String>(0))
                    .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
                    .map(|rows| rows.into_iter().map(WsPath::from_disk).collect())
                    .map_err(|e| sql(&e))
            })
            .await
    }

    /// [`Index::manifests`], but only of a finished index: `None`, without a wait, until a run over
    /// the whole workspace has succeeded since the open ([`Index::ready_result`]). Before that the
    /// list may be empty or old, and nothing may be concluded from what isn't in it.
    ///
    /// The readiness is asked first, and the list read then is whole: a ready index never stops
    /// being ready, and a rebuild that starts in between replaces the rows in one transaction, so
    /// the list is the one from before it or the one from after it.
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn finished_manifests(&self) -> Result<Option<Vec<WsPath>>, IndexError> {
        if *self.ready.borrow() != Readiness::Ready {
            return Ok(None);
        }
        self.manifests().await.map(Some)
    }

    /// The first sealed or candidate file with the SHA-256 `sha256` (bare hex), a sealed one
    /// first, then by path; not one that is missing, empty, a working document or under a
    /// `source/` folder (CORE-168; Appendix H "Duplicates"): what `asset.import`'s same-bytes
    /// warning names.
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn same_bytes(&self, sha256: &str) -> Result<Option<WsPath>, IndexError> {
        let sha256 = sha256.to_ascii_lowercase();
        self.db
            .call(move |conn| {
                query::same_bytes(conn, &sha256)
                    .map(|path| path.map(WsPath::from_disk))
                    .map_err(|e| sql(&e))
            })
            .await
    }

    /// The SHA-256 the asset's manifest records for `path` (`hashes`, or a run's
    /// `files[].sha256`), bare hex.
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn recorded_hash(&self, path: &WsPath) -> Result<Option<String>, IndexError> {
        let key = path_key(path.as_str());
        self.db
            .call(move |conn| {
                conn.query_row(
                    "SELECT sha256 FROM expected WHERE key = ?1",
                    params![key],
                    |r| r.get::<_, Option<String>>(0),
                )
                .optional()
                .map(Option::flatten)
                .map_err(|e| sql(&e))
            })
            .await
    }

    /// What the manifests record for `path`: its SHA-256 (`hashes`, or a run's
    /// `files[].sha256`, bare hex; `None` for a run file recorded without one) and whether the
    /// suite still expects it on disk (in `hashes`, or a file of an `open` run without
    /// `trashed_utc`). `None` when no manifest names it.
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn expected_entry(
        &self,
        path: &WsPath,
    ) -> Result<Option<(Option<String>, bool)>, IndexError> {
        let key = path_key(path.as_str());
        self.db
            .call(move |conn| {
                conn.query_row(
                    "SELECT sha256, tracked FROM expected WHERE key = ?1",
                    params![key],
                    |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, i64>(1)? != 0)),
                )
                .optional()
                .map_err(|e| sql(&e))
            })
            .await
    }

    /// Whether the row of `path` is verified (its hash read from the file, not trusted from a
    /// manifest); `None` without a row.
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn is_verified(&self, path: &WsPath) -> Result<Option<bool>, IndexError> {
        let key = path_key(path.as_str());
        self.db
            .call(move |conn| {
                conn.query_row(
                    "SELECT verified FROM files WHERE key = ?1",
                    params![key],
                    |r| r.get::<_, i64>(0),
                )
                .optional()
                .map(|v| v.map(|v| v != 0))
                .map_err(|e| sql(&e))
            })
            .await
    }

    /// Records what the watcher decided about a file `verify_pending` reported (CORE-010):
    /// its row takes `sha256` and `state` and becomes verified, so it is not reported again.
    /// A file without a row is left alone (the next reconcile finds it).
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn accept(
        &self,
        path: &WsPath,
        sha256: &str,
        state: FileState,
    ) -> Result<(), IndexError> {
        let key = path_key(path.as_str());
        lock(&self.mismatched).remove(&key);
        let sha256 = sha256.to_string();
        self.db
            .call(move |conn| {
                conn.execute(
                    "UPDATE files SET sha256 = ?2, state = ?3, verified = 1 WHERE key = ?1",
                    params![key, sha256, state.as_str()],
                )
                .map(drop)
                .map_err(|e| sql(&e))
            })
            .await
    }

    /// The assets whose manifest `inputs` or `pinned_inputs` name this one, as
    /// `(project, asset_id)`, sorted.
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn dependents(
        &self,
        project: &str,
        asset_id: &str,
    ) -> Result<Vec<(String, String)>, IndexError> {
        let (project, asset_id) = (project.to_string(), asset_id.to_string());
        self.db
            .call(move |conn| {
                let mut stmt = conn
                    .prepare(
                        "SELECT DISTINCT from_project, from_asset FROM edges
                         WHERE to_project = ?1 AND to_asset = ?2
                         ORDER BY from_project, from_asset",
                    )
                    .map_err(|e| sql(&e))?;
                stmt.query_map(params![project, asset_id], |r| Ok((r.get(0)?, r.get(1)?)))
                    .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
                    .map_err(|e| sql(&e))
            })
            .await
    }

    /// The edges whose target is one of `names` (`(project, asset_id)`), by source then
    /// target: what uses those assets, depth 1 (`asset.get`'s `used_by`; Task 7 passes every
    /// name that resolves to an asset through redirects).
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn edges_to_any(
        &self,
        names: &[(String, String)],
    ) -> Result<Vec<EdgeRow>, IndexError> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let names = names.to_vec();
        self.db
            .call(move |conn| {
                let values = vec!["(?, ?)"; names.len()].join(", ");
                let args: Vec<&String> = names.iter().flat_map(|(p, a)| [p, a]).collect();
                let mut stmt = conn
                    .prepare(&format!(
                        "SELECT from_project, from_asset, to_project, to_asset, to_version, kind
                         FROM edges WHERE (to_project, to_asset) IN (VALUES {values})
                         ORDER BY from_project, from_asset, to_project, to_asset, kind"
                    ))
                    .map_err(|e| sql(&e))?;
                stmt.query_map(rusqlite::params_from_iter(args), |r| {
                    Ok(EdgeRow {
                        from_project: r.get(0)?,
                        from_asset: r.get(1)?,
                        to_project: r.get(2)?,
                        to_asset: r.get(3)?,
                        to_version: r.get(4)?,
                        kind: r.get(5)?,
                    })
                })
                .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
                .map_err(|e| sql(&e))
            })
            .await
    }

    /// Sets a file's state (the watcher records human edits and repairs this way).
    ///
    /// # Errors
    /// [`IndexError::Sql`] when the database fails.
    pub async fn set_state(&self, path: &WsPath, state: FileState) -> Result<(), IndexError> {
        let key = path_key(path.as_str());
        lock(&self.mismatched).remove(&key);
        // A manifest gone `missing` (or back) changes which asset folders are live, and a file
        // gone `missing` may complete a gone folder.
        let manifest = kind_of(path) == FileKind::Manifest || state == FileState::Missing;
        let root = self.root.clone();
        self.db
            .call(move |conn| {
                let tx = conn.transaction().map_err(|e| sql(&e))?;
                tx.execute(
                    "UPDATE files SET state = ?2 WHERE key = ?1",
                    params![key, state.as_str()],
                )
                .map_err(|e| sql(&e))?;
                // Only the file's asset folder, and the rows whose `repair` reads its row, are
                // refreshed (CORE-154).
                if manifest {
                    match reconcile::folder_key_of(&key) {
                        Some(folder) => reconcile::refresh_repairs_near(
                            &tx,
                            &root,
                            reconcile::Near::default(),
                            &HashSet::from([folder]),
                        ),
                        None => reconcile::refresh_repairs(&tx, &root),
                    }
                    .map_err(|e| sql(&e))?;
                }
                tx.commit().map_err(|e| sql(&e))
            })
            .await
    }
}

impl Drop for Index {
    fn drop(&mut self) {
        self.close();
    }
}

impl ChangeSink for Index {
    /// Takes the store's `sha256` and `identity` as they are, without hashing the file again;
    /// a manifest is read once more to parse it. An event without an identity (a restore, a
    /// recovery) reconciles that path.
    fn applied<'a>(
        &'a self,
        events: &'a [StoreEvent],
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            if let Err(e) = reconcile::apply_events(self, events).await {
                tracing::warn!(error = %e, "the index missed store changes; the next reconcile catches up");
                let diagnostics = self.diagnostics();
                diagnostics.report(
                    &codes::INDEX_UNAVAILABLE, Op::of("index.apply_store_events"),
                    &format!("The index missed changes the suite made; lists may lag until its next scan catches up: {e}"),
                    serde_json::Value::Null,
                );
            } else {
                self.passed(Op::of("index.apply_store_events"));
            }
        })
    }
}
