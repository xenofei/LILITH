//! Phase 1 of a backup run, the stage (OPS-074, OPS-075; Appendix L "The stage folder and the
//! two phases"), and the overlay a whole-workspace restore puts it back with (OPS-087).
//!
//! **Staging** ([`make`]). The stage folder `<local>\backup-stage\` is emptied first. Then the
//! core's write gate (ARCH-084, [`crate::write_gate`]) is paused: new store writes wait, and
//! the writes already running get [`crate::write_gate::DRAIN_WITHIN`] to end; if they haven't,
//! the writes resume, the stage is removed and the run ends with `backup.busy`. Once they have,
//! the suite's and the workspace's state database actors are parked, so their queued jobs wait
//! too, and only the small mutable set is copied:
//!
//! - each `state.db` by `VACUUM INTO` on its parked connection, then `PRAGMA integrity_check` on
//!   the copy (kind `sqlite`); the actors are let go as soon as both copies are made, so
//!   their jobs wait only for those;
//! - from the workspace, its manifests (`projects/<p>/assets/<a>/*.manifest.json`), logs
//!   (`queue/*.jsonl`, `registry/*.jsonl`), YAML files (`lilith.yaml` and the other YAML
//!   files at the workspace's top, in `registry/`, in each project folder and in each asset
//!   folder) and each project's `progress.md` (kind `file`);
//! - from the local data, `usage-loose.jsonl` and the pick log's `picks.jsonl` (kind `file`).
//!
//! Each `.jsonl` log is copied while its append lock is held (ARCH-081), so a line another
//! process is appending is in the copy whole or not at all.
//!
//! `stage-map.json` is written and the writes resume; the pause's length is logged in
//! milliseconds, with no path. Nothing large is copied during the pause: the append-only or
//! content-addressed folders of the workspace's local data (the rolling document snapshots
//! `snapshots\`, the assistant's conversations `assistant\` and the pick log's `picks\`) are
//! listed in the map as `live` items, for phase 2 to back up where they are. A copy or a check
//! that fails removes the stage, and the run ends with `store.io`.
//!
//! **The map** gives each item's `restores_to` as a token path (`<workspace>`, `<data>`,
//! `<local>`, `<workspace-local>` and a `/`-separated rest), never an absolute path; `roots`
//! holds the folder each token stood for.
//!
//! **Overlay** ([`overlay`]): each item is copied to its token path under the restore's
//! targets, a staged one from the stage and a live one from where the restore put the folders
//! the backup held. Every path is checked, and every staged copy's SHA-256 compared with the
//! map's, before anything is written: a path that would leave its target, or a target outside
//! the folders a restore may write (any token's in the restore's side folder; only
//! `<workspace-local>`'s in the restored workspace's new local data folder), is refused, and a
//! mismatch fails the overlay. Nothing is replaced: a file already at a target is an error.
//!
//! **Cancelling.** [`make`] dropped mid-copy resumes the writes and lets the actors go, as the
//! drop of each guard does, but the blocking copy it was waiting on keeps running to its end,
//! and may still copy files and write `stage-map.json`. So [`make`] must not be dropped while a
//! later run could start: a run calls it in a task it owns, which always awaits it, and holds
//! the backup lock until that task has ended ([`super::run`]), so the next run, which empties
//! the stage folder first, can't meet a copy still going.
//!
//! **Contention.** A log whose append lock another process holds past the store's retry budget
//! (10 s) ends the stage like writes that don't drain: `backup.busy`, not `store.io`.

use std::collections::BTreeMap;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};

use futures_util::future::BoxFuture;
use lil_platform::{Clock, Env};
use lil_protocol::codes;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::state::{Parked, StateDb};
use crate::store::{FailPoints, fsops};
use crate::write_gate;

/// The stage folder's name in the local data folder.
pub const STAGE_DIR: &str = "backup-stage";
/// The map's file name in the stage folder.
pub const MAP_FILE: &str = "stage-map.json";
/// `stage-map.json`'s `version`.
pub const MAP_VERSION: u32 = 1;

/// The tokens a map's paths start with (Appendix L).
pub const WORKSPACE: &str = "<workspace>";
pub const DATA: &str = "<data>";
pub const LOCAL: &str = "<local>";
pub const WORKSPACE_LOCAL: &str = "<workspace-local>";

/// The append-only or content-addressed folders of the workspace's local data, backed up
/// live (OPS-071; APP-090, AI-087, CORE-176).
const LIVE_FOLDERS: [&str; 3] = ["snapshots", "assistant", "picks"];

/// `stage-map.json` (Appendix L).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageMap {
    pub version: u32,
    /// RFC 3339, UTC.
    pub made: String,
    /// Each token's folder as backed up: the only absolute paths in the map.
    pub roots: BTreeMap<String, String>,
    pub items: Vec<StageItem>,
}

/// One item of the map: exactly one of `staged` and `live`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageItem {
    /// The copy's path in the stage, `/`-separated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staged: Option<String>,
    /// A token path backed up where it lives (the same as `restores_to`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<String>,
    pub restores_to: String,
    pub kind: ItemKind,
    /// The staged copy's SHA-256; `None` (`null`) for a live item.
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    Sqlite,
    File,
    Folder,
}

/// A folder for each token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tokens {
    pub workspace: PathBuf,
    pub data: PathBuf,
    pub local: PathBuf,
    pub workspace_local: PathBuf,
}

impl Tokens {
    /// The folder of `token`, if it is one.
    pub fn get(&self, token: &str) -> Option<&Path> {
        match token {
            WORKSPACE => Some(&self.workspace),
            DATA => Some(&self.data),
            LOCAL => Some(&self.local),
            WORKSPACE_LOCAL => Some(&self.workspace_local),
            _ => None,
        }
    }

    fn all(&self) -> [(&'static str, &Path); 4] {
        [
            (WORKSPACE, &self.workspace),
            (DATA, &self.data),
            (LOCAL, &self.local),
            (WORKSPACE_LOCAL, &self.workspace_local),
        ]
    }
}

/// Run while the writes are paused, after the databases are parked: a test's hook.
#[doc(hidden)]
pub type WhilePaused = Box<dyn FnOnce() -> PausedFuture + Send>;

/// What a [`WhilePaused`] hook returns.
#[doc(hidden)]
pub type PausedFuture = BoxFuture<'static, ()>;

/// Run each time the stage finds a log's append lock held, before it waits: a test's hook.
#[doc(hidden)]
pub type LogLocked = Arc<dyn Fn() + Send + Sync>;

/// What [`make`] stages.
pub struct StageCtx {
    pub env: Env,
    /// The workspace folder.
    pub workspace: PathBuf,
    /// Its local data folder (CORE-005).
    pub workspace_local: PathBuf,
    /// The suite `state.db`.
    pub suite_db: Arc<StateDb>,
    /// The workspace's read-write `state.db`.
    pub workspace_db: Arc<StateDb>,
    /// For the map's `made`.
    pub clock: Arc<dyn Clock>,
    /// How long the pause waits for running writes: [`write_gate::DRAIN_WITHIN`].
    pub drain_within: Duration,
    /// A test's hook; `None` outside the tests.
    #[doc(hidden)]
    pub while_paused: Option<WhilePaused>,
    /// A test's hook; `None` outside the tests.
    #[doc(hidden)]
    pub log_locked: Option<LogLocked>,
}

impl std::fmt::Debug for StageCtx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StageCtx")
            .field("workspace", &self.workspace)
            .field("workspace_local", &self.workspace_local)
            .field("drain_within", &self.drain_within)
            .finish_non_exhaustive()
    }
}

/// A finished stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Staged {
    /// The stage folder.
    pub folder: PathBuf,
    pub map: StageMap,
    /// How long the writes were paused.
    pub paused_ms: u64,
}

/// Why staging or an overlay failed. No message holds a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageError {
    /// The writes running when the pause began didn't end in time (`backup.busy`).
    Busy,
    /// A copy, a check or a file call failed (`store.io`).
    Io(String),
    /// The map names a path that leaves its target, or a target outside the restore's
    /// folders (`store.path_invalid`).
    Refused(String),
}

impl StageError {
    /// The error code (Appendix D).
    pub fn code(&self) -> &'static str {
        match self {
            StageError::Busy => codes::BACKUP_BUSY.code,
            StageError::Io(_) => codes::STORE_IO.code,
            StageError::Refused(_) => codes::STORE_PATH_INVALID.code,
        }
    }

    /// The error's words.
    pub fn message(&self) -> String {
        match self {
            StageError::Busy => "LILITH was busy writing and couldn't pause its writes for the \
                                 backup. Try again in a moment."
                .to_string(),
            StageError::Io(why) => format!("The backup's copy of LILITH's data failed: {why}"),
            StageError::Refused(why) => format!(
                "The backup's record of where LILITH's data goes is damaged, so none of it was \
                 put in place: {why}"
            ),
        }
    }
}

impl std::fmt::Display for StageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for StageError {}

/// `<local>\backup-stage`.
pub fn folder(env: &Env) -> PathBuf {
    env.local_dir().join(STAGE_DIR)
}

/// Removes the stage folder ([`folder`]) and everything in it; a folder that isn't there is
/// no error.
///
/// # Errors
/// The file call's error.
pub fn remove(env: &Env) -> io::Result<()> {
    remove_stage(&folder(env))
}

/// The bytes a backup would read now (Appendix L `no_room`): the settings folder whole, the
/// suite's local data items, and, for `workspace` (its folder and its local data folder, when
/// that can be worked out), the workspace folder whole and its local data items. A file or
/// folder that isn't there, or can't be read, counts as nothing. It blocks: run it off the
/// async threads.
pub fn backed_up_bytes(env: &Env, workspace: Option<(&Path, Option<&Path>)>) -> u64 {
    let folder = |p: &Path| super::run::folder_size(p).unwrap_or(0);
    let file = |p: &Path| {
        std::fs::symlink_metadata(lil_platform::fs::long_path(p))
            .ok()
            .filter(std::fs::Metadata::is_file)
            .map_or(0, |m| m.len())
    };
    let local = env.local_dir();
    let mut total = folder(&env.data_dir())
        .saturating_add(file(&local.join("state.db")))
        .saturating_add(file(&local.join("usage-loose.jsonl")));
    if let Some((root, workspace_local)) = workspace {
        total = total.saturating_add(folder(root));
        if let Some(workspace_local) = workspace_local {
            total = total
                .saturating_add(file(&workspace_local.join("state.db")))
                .saturating_add(file(&workspace_local.join("picks.jsonl")));
            for live in LIVE_FOLDERS {
                total = total.saturating_add(folder(&workspace_local.join(live)));
            }
        }
    }
    total
}

/// [`remove`] on the stage folder `stage` already worked out from the [`Env`].
fn remove_stage(stage: &Path) -> io::Result<()> {
    match fsops::remove_dir_all(stage) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// One copy to make during the pause.
struct ToCopy {
    from: PathBuf,
    /// `/`-separated, relative to the stage.
    staged: String,
    restores_to: String,
    kind: ItemKind,
}

/// Phase 1 (module docs).
///
/// # Errors
/// [`StageError::Busy`] when the running writes didn't end within `ctx.drain_within`;
/// [`StageError::Io`] when the stage can't be made, a database can't be parked, copied or
/// checked, or a file can't be copied or hashed. The stage is removed on every error.
pub async fn make(ctx: StageCtx) -> Result<Staged, StageError> {
    let StageCtx {
        env,
        workspace,
        workspace_local,
        suite_db,
        workspace_db,
        clock,
        drain_within,
        while_paused,
        log_locked,
    } = ctx;
    let stage = folder(&env);
    let roots = Tokens {
        workspace,
        data: env.data_dir(),
        local: env.local_dir(),
        workspace_local,
    };
    blocking({
        let stage = stage.clone();
        move || {
            remove_stage(&stage)?;
            fsops::ensure_dir(&stage)
        }
    })
    .await
    .map_err(|e| io_error("the folder for the backup's copies can't be made", &e))?;
    let made = lil_schema::time::rfc3339(
        clock
            .utc_now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX)),
    );
    let result = staged(
        &stage,
        &roots,
        made,
        &suite_db,
        &workspace_db,
        drain_within,
        (while_paused, log_locked),
    )
    .await;
    if result.is_err() {
        let stage = stage.clone();
        if let Err(e) = blocking(move || remove_stage(&stage)).await {
            tracing::warn!(error = %e.kind(), "the backup stage couldn't be removed after a failed stage");
        }
    }
    let (map, paused_ms) = result?;
    Ok(Staged {
        folder: stage,
        map,
        paused_ms,
    })
}

/// The pause and everything in it. `hooks`: a test's ([`StageCtx::while_paused`],
/// [`StageCtx::log_locked`]).
async fn staged(
    stage: &Path,
    roots: &Tokens,
    made: String,
    suite_db: &StateDb,
    workspace_db: &StateDb,
    drain_within: Duration,
    hooks: (Option<WhilePaused>, Option<LogLocked>),
) -> Result<(StageMap, u64), StageError> {
    let (while_paused, log_locked) = hooks;
    let gate = write_gate::gate();
    let started = Instant::now();
    let Ok(paused) = gate.pause(drain_within).await else {
        tracing::warn!(
            answered = true,
            waited_ms = millis(started.elapsed()),
            "suite writes didn't end in time for the backup stage; the writes resumed"
        );
        return Err(StageError::Busy);
    };
    let inside = async {
        let suite = park(suite_db).await?;
        let workspace = park(workspace_db).await?;
        if let Some(hook) = while_paused {
            hook().await;
        }
        let mut items = Vec::new();
        for (parked, token, staged) in [
            (&suite, LOCAL, "local/state.db"),
            (&workspace, WORKSPACE_LOCAL, "workspace-local/state.db"),
        ] {
            let to = stage.join(staged);
            blocking({
                let dir = to.parent().expect("a file in the stage").to_path_buf();
                move || fsops::ensure_dir(&dir)
            })
            .await
            .map_err(|e| io_error("the folder for the backup's copies can't be made", &e))?;
            parked.vacuum_into(&to).await.map_err(|e| {
                // Its kind only: SQLite's own words are no owner's.
                tracing::warn!(
                    kind = e.kind(),
                    "a state database couldn't be copied and checked"
                );
                StageError::Io("a state database couldn't be copied and checked".to_string())
            })?;
            items.push(ToCopy {
                from: to,
                staged: staged.to_string(),
                restores_to: format!("{token}/state.db"),
                kind: ItemKind::Sqlite,
            });
        }
        // Both copies are made: the actors are let go before the files are copied, so state
        // reads stall only for the two `VACUUM INTO`s.
        drop((suite, workspace));
        let (stage, roots) = (stage.to_path_buf(), roots.clone());
        blocking(move || {
            let mut copies = small_files(&roots)?;
            for copy in &mut copies {
                let to = stage.join(&copy.staged);
                fsops::ensure_dir(to.parent().expect("a file in the stage"))?;
                // A log is copied under its append lock, so no other process's half-written
                // line is in the copy.
                if ends_with_ci(&copy.staged, ".jsonl") {
                    let on_held = || {
                        if let Some(hook) = &log_locked {
                            hook();
                        }
                    };
                    fsops::copy_new_locked(&copy.from, &to, &on_held)?;
                } else {
                    fsops::copy_new(&copy.from, &to)?;
                }
                copy.from = to;
            }
            items.extend(copies);
            let mut entries = Vec::new();
            for copy in items {
                entries.push(StageItem {
                    sha256: Some(sha256_file(&copy.from)?),
                    staged: Some(copy.staged),
                    live: None,
                    restores_to: copy.restores_to,
                    kind: copy.kind,
                });
            }
            entries.extend(live_items(&roots));
            let map = StageMap {
                version: MAP_VERSION,
                made,
                roots: roots
                    .all()
                    .into_iter()
                    .map(|(token, path)| (token.to_string(), path.display().to_string()))
                    .collect(),
                items: entries,
            };
            let text = serde_json::to_vec_pretty(&map).expect("a stage map serialises");
            fsops::write_new_file(
                &stage.join(MAP_FILE),
                ".stage-map.json.tmp",
                &text,
                &FailPoints::none(),
            )?;
            Ok(map)
        })
        .await
        .map_err(|e| {
            // Only a log's append lock held past the retry budget gives `WouldBlock`
            // (`fsops::copy_new_locked`): contention, like writes that don't drain.
            if e.kind() == io::ErrorKind::WouldBlock {
                tracing::warn!(
                    "a log stayed locked past the retry budget; the backup stage ends busy"
                );
                StageError::Busy
            } else {
                io_error("a file couldn't be copied for the backup", &e)
            }
        })
    };
    let map = inside.await;
    // The actors were let go after the second copy (or when `inside` failed); this resumes the
    // store's writes.
    drop(paused);
    let paused_ms = millis(started.elapsed());
    tracing::info!(paused_ms, "suite writes were paused for the backup stage");
    map.map(|map| (map, paused_ms))
}

async fn park(db: &StateDb) -> Result<Parked, StageError> {
    db.park().await.map_err(|e| {
        // Its kind only: SQLite's own words are no owner's.
        tracing::warn!(
            kind = e.kind(),
            "a state database couldn't be paused for the backup"
        );
        StageError::Io("a state database couldn't be paused for the backup".to_string())
    })
}

fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

fn io_error(what: &str, e: &io::Error) -> StageError {
    StageError::Io(format!("{what} ({})", e.kind()))
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| io::Error::other(format!("a blocking task stopped: {e}")))?
}

/// The small mutable files of the workspace and the local data that are there now (module
/// docs), each with its stage path and token path.
fn small_files(roots: &Tokens) -> io::Result<Vec<ToCopy>> {
    let mut found = Vec::new();
    let ws = &roots.workspace;
    let mut take = |rel: String, from: PathBuf| {
        found.push(ToCopy {
            from,
            staged: format!("workspace/{rel}"),
            restores_to: format!("{WORKSPACE}/{rel}"),
            kind: ItemKind::File,
        });
    };
    let yaml = |n: &str| ends_with_ci(n, ".yaml") || ends_with_ci(n, ".yml");
    for name in files_in(ws)? {
        if yaml(&name) {
            take(name.clone(), ws.join(&name));
        }
    }
    for name in files_in(&ws.join("registry"))? {
        if yaml(&name) || ends_with_ci(&name, ".jsonl") {
            take(format!("registry/{name}"), ws.join("registry").join(&name));
        }
    }
    for name in files_in(&ws.join("queue"))? {
        if ends_with_ci(&name, ".jsonl") {
            take(format!("queue/{name}"), ws.join("queue").join(&name));
        }
    }
    for project in folders_in(&ws.join("projects"))? {
        let p = ws.join("projects").join(&project);
        for name in files_in(&p)? {
            if yaml(&name) || name.eq_ignore_ascii_case("progress.md") {
                take(format!("projects/{project}/{name}"), p.join(&name));
            }
        }
        for asset in folders_in(&p.join("assets"))? {
            let a = p.join("assets").join(&asset);
            for name in files_in(&a)? {
                if ends_with_ci(&name, ".manifest.json") || yaml(&name) {
                    take(
                        format!("projects/{project}/assets/{asset}/{name}"),
                        a.join(&name),
                    );
                }
            }
        }
    }
    for (token, root, name, staged) in [
        (
            LOCAL,
            &roots.local,
            "usage-loose.jsonl",
            "local/usage-loose.jsonl",
        ),
        (
            WORKSPACE_LOCAL,
            &roots.workspace_local,
            "picks.jsonl",
            "workspace-local/picks.jsonl",
        ),
    ] {
        let from = root.join(name);
        match std::fs::symlink_metadata(lil_platform::fs::long_path(&from)) {
            Ok(_) => found.push(ToCopy {
                from,
                staged: staged.to_string(),
                restores_to: format!("{token}/{name}"),
                kind: ItemKind::File,
            }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(found)
}

/// The live folders that are there now.
fn live_items(roots: &Tokens) -> Vec<StageItem> {
    LIVE_FOLDERS
        .iter()
        .filter(|name| is_plain_dir(&roots.workspace_local.join(name)))
        .map(|name| {
            let at = format!("{WORKSPACE_LOCAL}/{name}");
            StageItem {
                staged: None,
                live: Some(at.clone()),
                restores_to: at,
                kind: ItemKind::Folder,
                sha256: None,
            }
        })
        .collect()
}

fn ends_with_ci(name: &str, suffix: &str) -> bool {
    name.len() >= suffix.len()
        && name.is_char_boundary(name.len() - suffix.len())
        && name[name.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

/// A folder that is no link.
fn is_plain_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(lil_platform::fs::long_path(path))
        .is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
}

/// The names in `dir` whose entries pass `keep`; none when `dir` isn't there. Links are
/// left out.
fn names_in(dir: &Path, keep: fn(&std::fs::Metadata) -> bool) -> io::Result<Vec<String>> {
    let entries = match std::fs::read_dir(lil_platform::fs::long_path(dir)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry?;
        let meta = entry.metadata()?;
        if meta.file_type().is_symlink() || !keep(&meta) {
            continue;
        }
        if let Some(name) = entry.file_name().to_str() {
            names.push(name.to_string());
        }
    }
    names.sort();
    Ok(names)
}

pub(crate) fn files_in(dir: &Path) -> io::Result<Vec<String>> {
    names_in(dir, std::fs::Metadata::is_file)
}

pub(crate) fn folders_in(dir: &Path) -> io::Result<Vec<String>> {
    names_in(dir, std::fs::Metadata::is_dir)
}

pub(crate) fn sha256_file(path: &Path) -> io::Result<String> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(lil_platform::fs::long_path(path))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

// ---------------------------------------------------------------------------------------------
// Overlay.
// ---------------------------------------------------------------------------------------------

/// Where an overlay may write (OPS-075, OPS-087).
#[derive(Debug, Clone, Copy)]
pub struct Within<'a> {
    /// The restore's side folder: any token's target may lie in it.
    pub side_folder: &'a Path,
    /// The restored workspace's new local data folder, when it has one: only the
    /// `<workspace-local>` target may lie in it.
    pub new_local_data: Option<&'a Path>,
}

/// Puts `map`'s items in place (module docs): a staged item from `staged_folder`, a live one
/// from `live_from` (the folder the restore put each token's backed-up folder in), each to its
/// token path under `targets`.
///
/// Every path is checked and every staged copy's SHA-256 is compared with the map's before
/// anything is written. Error messages name an item by its kind and, in plain words, the folder
/// its token stands for; never by a path or a token.
///
/// # Errors
/// [`StageError::Refused`] for a token path or a staged path that would leave its folder, an
/// unknown token, an item with both or neither of `staged` and `live`, a `live` that isn't its
/// `restores_to`, or a target outside `within` (nothing is written then);
/// [`StageError::Io`] for a staged copy that can't be read or whose SHA-256 isn't the map's
/// (nothing is written then), a source that is missing, a file already at a target, or a
/// failed file call.
pub fn overlay(
    map: &StageMap,
    staged_folder: &Path,
    live_from: &Tokens,
    targets: &Tokens,
    within: &Within<'_>,
) -> Result<(), StageError> {
    // Every path first, so a refused one writes nothing.
    let mut plan = Vec::new();
    for item in &map.items {
        let (token, rest) = token_path(&item.restores_to)?;
        let base = targets.get(token).ok_or_else(unknown_place)?;
        if !may_write(token, base, within) {
            return Err(StageError::Refused(format!(
                "an item of {} would go outside the folders a restore may write",
                place(token)
            )));
        }
        let to = base.join(&rest);
        let from = match (&item.staged, &item.live) {
            (Some(staged), None) => {
                if item.sha256.is_none() {
                    return Err(StageError::Refused(format!(
                        "an item of {} has no checksum to check its copy by",
                        place(token)
                    )));
                }
                staged_folder.join(relative(staged)?)
            }
            (None, Some(live)) if *live == item.restores_to => {
                live_from.get(token).ok_or_else(unknown_place)?.join(&rest)
            }
            _ => {
                return Err(StageError::Refused(format!(
                    "an item of {} doesn't say clearly where its copy is",
                    place(token)
                )));
            }
        };
        plan.push((item, token, from, to));
    }
    // Then every staged copy's SHA-256, so a damaged stage writes nothing.
    for (item, token, from, _) in &plan {
        if let Some(want) = &item.sha256
            && item.staged.is_some()
        {
            let found = sha256_file(from).map_err(|e| {
                StageError::Io(format!(
                    "the backup's copy of a {} of {} can't be read ({})",
                    kind_word(item.kind),
                    place(token),
                    e.kind()
                ))
            })?;
            if !found.eq_ignore_ascii_case(want) {
                return Err(StageError::Io(format!(
                    "the backup's copy of a {} of {} doesn't match the checksum the backup \
                     recorded",
                    kind_word(item.kind),
                    place(token)
                )));
            }
        }
    }
    for (item, token, from, to) in plan {
        let copied = match item.kind {
            ItemKind::Folder => copy_tree(&from, &to),
            ItemKind::File | ItemKind::Sqlite => to
                .parent()
                .map_or(Ok(()), fsops::ensure_dir)
                .and_then(|()| fsops::copy_new(&from, &to).map(|_| ())),
        };
        copied.map_err(|e| {
            StageError::Io(format!(
                "a {} of {} couldn't be put in place ({})",
                kind_word(item.kind),
                place(token),
                put_words(e.kind())
            ))
        })?;
    }
    Ok(())
}

/// Why a copy couldn't be put in place, in plain words: a copy into its new place meets a file
/// already there or a refused access; anything else is a write that failed.
fn put_words(kind: io::ErrorKind) -> &'static str {
    match kind {
        io::ErrorKind::AlreadyExists => "a file is already there",
        io::ErrorKind::PermissionDenied => "Windows refused access",
        _ => "it couldn't be written",
    }
}

/// An item's kind in an error message.
fn kind_word(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Sqlite => "database",
        ItemKind::File => "file",
        ItemKind::Folder => "folder",
    }
}

/// A token's folder in an error message, in plain words.
fn place(token: &str) -> &'static str {
    match token {
        WORKSPACE => "the workspace",
        DATA => "LILITH's settings",
        LOCAL => "LILITH's local data",
        WORKSPACE_LOCAL => "the workspace's local data",
        _ => "a folder LILITH doesn't know",
    }
}

/// An item whose token names no folder the restore knows.
fn unknown_place() -> StageError {
    StageError::Refused("an item names a folder LILITH doesn't know".into())
}

/// `<token>/<rest>`: the token and the checked rest.
fn token_path(path: &str) -> Result<(&str, PathBuf), StageError> {
    let (token, rest) = path.split_once('/').unwrap_or((path, ""));
    if !(token.starts_with('<') && token.ends_with('>')) {
        return Err(StageError::Refused(
            "an item doesn't say which folder it goes in".into(),
        ));
    }
    Ok((token, relative(rest)?))
}

/// A `/`-separated relative path made only of plain names: no root, drive, `.` or `..`, no
/// empty part and no `\` or `:`, so it can't leave the folder it is joined to.
pub(crate) fn relative(rest: &str) -> Result<PathBuf, StageError> {
    let leaves = || StageError::Refused("an item's path would lead out of its folder".into());
    let mut out = PathBuf::new();
    for part in rest.split('/') {
        if part.is_empty() || part == "." || part == ".." || part.contains(['\\', ':']) {
            return Err(leaves());
        }
        out.push(part);
    }
    if out.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(leaves());
    }
    Ok(out)
}

/// Whether `token`'s target `path` may be written: it is `within`'s side folder or inside it,
/// or, for `<workspace-local>` only, the new local data folder or inside it (a restore writes
/// the workspace's local data there and nothing else). Compared by components without regard
/// to case; a path with `.` or `..` in it is never inside.
fn may_write(token: &str, path: &Path, within: &Within<'_>) -> bool {
    inside(path, within.side_folder)
        || (token == WORKSPACE_LOCAL && within.new_local_data.is_some_and(|f| inside(path, f)))
}

pub(crate) fn inside(path: &Path, folder: &Path) -> bool {
    let plain = |p: &Path| {
        p.is_absolute()
            && p.components()
                .all(|c| !matches!(c, Component::CurDir | Component::ParentDir))
    };
    if !plain(path) || !plain(folder) {
        return false;
    }
    let key = |c: Component<'_>| c.as_os_str().to_string_lossy().to_lowercase();
    let (mut p, f) = (path.components(), folder.components());
    for want in f {
        match p.next() {
            Some(got) if key(got) == key(want) => {}
            _ => return false,
        }
    }
    true
}

/// Copies the folder `from` to `to` (made), file by file, never replacing a file; links are
/// left out.
pub(crate) fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    fsops::ensure_dir(to)?;
    for name in files_in(from)? {
        fsops::copy_new(&from.join(&name), &to.join(&name))?;
    }
    for name in folders_in(from)? {
        copy_tree(&from.join(&name), &to.join(&name))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: OPS-075
    fn a_token_path_never_leaves_its_folder() {
        for bad in [
            "<workspace>/../x",
            "<workspace>/a/../../x",
            "<workspace>/./x",
            "<workspace>//x",
            "<workspace>/C:/x",
            "<workspace>/a\\..\\x",
            "<workspace>/",
            "<workspace>",
            "C:/x",
            "/x",
        ] {
            assert!(token_path(bad).is_err(), "{bad} was taken");
        }
        let (token, rest) = token_path("<workspace-local>/picks/thumbs/a.png").unwrap();
        assert_eq!(token, WORKSPACE_LOCAL);
        assert_eq!(rest, Path::new("picks").join("thumbs").join("a.png"));
    }

    #[test] // spec: OPS-087
    fn a_target_must_lie_in_the_side_folder_or_the_new_local_data_folder() {
        let side = Path::new(r"C:\restore\side");
        let local = Path::new(r"D:\.lilith-local\abc");
        let within = Within {
            side_folder: side,
            new_local_data: Some(local),
        };
        for token in [WORKSPACE, DATA, LOCAL, WORKSPACE_LOCAL] {
            assert!(may_write(
                token,
                Path::new(r"C:\restore\side\workspace"),
                &within
            ));
            assert!(may_write(token, Path::new(r"c:\RESTORE\Side"), &within));
            assert!(!may_write(token, Path::new(r"C:\restore\sidecar"), &within));
            assert!(!may_write(
                token,
                Path::new(r"C:\restore\side\..\x"),
                &within
            ));
            assert!(!may_write(token, Path::new(r"C:\restore"), &within));
        }
        assert!(may_write(
            WORKSPACE_LOCAL,
            Path::new(r"D:\.lilith-local\abc"),
            &within
        ));
        for token in [WORKSPACE, DATA, LOCAL] {
            assert!(
                !may_write(token, Path::new(r"D:\.lilith-local\abc"), &within),
                "{token} never goes to the new local data folder"
            );
        }
        assert!(!may_write(
            WORKSPACE_LOCAL,
            Path::new(r"D:\.lilith-local\abd"),
            &Within {
                side_folder: side,
                new_local_data: None
            }
        ));
    }

    #[test]
    fn the_map_serialises_as_appendix_l_says() {
        let map = StageMap {
            version: 1,
            made: "2026-12-19T10:00:00Z".into(),
            roots: BTreeMap::from([(WORKSPACE.to_string(), r"C:\ws".to_string())]),
            items: vec![
                StageItem {
                    staged: Some("local/state.db".into()),
                    live: None,
                    restores_to: "<local>/state.db".into(),
                    kind: ItemKind::Sqlite,
                    sha256: Some("ab".into()),
                },
                StageItem {
                    staged: None,
                    live: Some("<workspace-local>/picks".into()),
                    restores_to: "<workspace-local>/picks".into(),
                    kind: ItemKind::Folder,
                    sha256: None,
                },
            ],
        };
        let value = serde_json::to_value(&map).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "version": 1,
                "made": "2026-12-19T10:00:00Z",
                "roots": {"<workspace>": r"C:\ws"},
                "items": [
                    {"staged": "local/state.db", "restores_to": "<local>/state.db",
                     "kind": "sqlite", "sha256": "ab"},
                    {"live": "<workspace-local>/picks", "restores_to": "<workspace-local>/picks",
                     "kind": "folder", "sha256": null}
                ]
            })
        );
        assert_eq!(serde_json::from_value::<StageMap>(value).unwrap(), map);
    }
}
