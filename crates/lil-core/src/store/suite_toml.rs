//! `suite.toml` writes (CORE-007, ARCH-090; owner decision 1): the core is the file's only
//! writer. `lil workspace init|use` reach it through the tools `workspace.create` and
//! `workspace.set_default`; the caps change only through `app/caps.set` ([`set_caps`],
//! CORE-008), and the desktop settings only through `app/desktop.set` ([`set_desktop`],
//! APP-146).
//!
//! A registration also records the workspace id (QA-038) in the folder's `[[workspaces]]`
//! entry (`id = '<16 hex>'`), and moves the entry of a registered workspace whose folder is
//! gone when the new folder carries its id (ruling R4, [`register_workspace_moving`]). An open
//! records the id too ([`record_workspace_id`]).
//!
//! An edit is targeted (`lil_schema::suite_edit::register`, through `toml_edit`), so comments,
//! key order and unknown keys and tables survive. The write is the store's swap, applied to a
//! file outside any workspace:
//! 1. read the file and take its SHA-256. No file is an empty text, unless the legacy data
//!    folder has a `suite.toml` (R4, `Env::suite_toml_to_read`): then its text is the starting
//!    point and the result goes to the new file. The legacy file is only read, never written;
//! 2. `register`; an unchanged text is not written;
//! 3. the fail point `store.suite_toml`;
//! 4. hash the file again: a change since step 1 is an outside change;
//! 5. write `.suite.toml.lil-tmp-<pid>-<n>` beside it (flushed before it is closed) and swap it
//!    in: `ReplaceFileW` with the backup `.suite.toml.lil-bak-<pid>-<n>` for an existing file,
//!    `move_new` for a file that doesn't exist yet (`ReplaceFileW` needs an existing target).
//!    Errors 80 and 183 from `move_new` mean another writer created the file meanwhile, an
//!    outside change;
//! 6. the backup is removed only if its hash equals step 1's (hashed and deleted through one
//!    unshared handle, the store's `remove_if_hash`). Otherwise an outside edit landed between
//!    steps 4 and 5: it is put back with `ReplaceFileW`, and the second backup is removed only
//!    if it holds this core's bytes. Anything else in it is a newer outside save, which the
//!    store's `set_aside` keeps beside the file as `suite.toml.lil-conflict-<utc>`.
//!
//! The fail points are the store's at the same steps: `store.replace` just before the replace,
//! or before the `move_new` that creates a file that doesn't exist yet (as before the store's
//! own create of a new file), `store.after_replace` just after the replace, and
//! `store.put_back` after the put-back's replace. A create has no backup, so the last two come
//! only when the file existed.
//!
//! An outside change re-reads and re-applies once; a second one is `store.hash_conflict`, and
//! so is a put-back that kept a newer save (`data.kept` names the copy). Sharing violations
//! are retried under the store's budget (`store.busy` after 10 s). A failure after the
//! replace is `store.io` naming the backup, which then holds the replaced version and stays.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use lil_platform::Env;
use lil_platform::fs::{RetryClass, classify};
use lil_platform::names::{BAK_MARKER, TMP_MARKER};
use lil_platform::paths::folder_key;
use lil_schema::{SuiteToml, sha256_hex, suite_edit};

use super::failpoints::FailPoints;
use super::fsops;
use super::paths::WsPath;
use super::write::{Backoff, StoreError, remove_if_hash, remove_temp, set_aside};

/// The name `suite.toml` errors carry as their path.
const LABEL: &str = "suite.toml";

/// Keeps the `<pid>-<n>` names of concurrent writes apart; steps by 2, so `n + 1` (the
/// put-back's second backup) never collides with another write's `n`.
static NEXT_N: AtomicU64 = AtomicU64::new(1);

/// How one swap attempt ended.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Swap {
    Done,
    /// The file changed outside this core since it was read; nothing of the change was lost.
    Changed,
    /// The put-back met a newer outside save, which was kept at this visible copy.
    Kept(PathBuf),
}

/// Registers the workspace folder `path` in `env`'s `suite.toml` unless it is registered
/// already (folders compared with `folder_key`, ruling Q6: the stored spelling is kept), and
/// with `make_default` makes it `default_workspace`. Returns whether the file was written.
/// [`register_workspace_moving`], without saying which registration moved.
///
/// # Errors
/// - `store.path_invalid`: `path` isn't valid Unicode;
/// - `store.io`: the file can't be read or written, isn't UTF-8 or isn't TOML the editor can
///   change (it is left as it is);
/// - `store.hash_conflict`: it changed outside the core twice while this ran;
/// - `store.busy`, `store.disk_full`.
pub async fn register_workspace(
    env: &Env,
    path: &Path,
    make_default: bool,
    fp: &FailPoints,
) -> Result<bool, StoreError> {
    register_workspace_moving(env, path, make_default, fp)
        .await
        .map(|r| r.written)
}

/// What [`register_workspace_moving`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registered {
    /// Whether `suite.toml` was written.
    pub written: bool,
    /// The registered path of the workspace whose registration moved to the new folder
    /// (ruling R4), as it was written there.
    pub moved_from: Option<String>,
}

/// [`register_workspace`], also recording the folder's workspace id (`Env::workspace_id`,
/// QA-038) in its entry. When `path` isn't registered yet and a registered workspace whose
/// folder is gone has its id (the `id` recorded in its entry, else the hash of its registered
/// path), that registration moves to `path` (ruling R4): one entry, and a moved default stays
/// the default. The id is read before the edit; a copy of a registered workspace must have
/// been given its own id first (ruling R5).
///
/// # Errors
/// As [`register_workspace`].
pub async fn register_workspace_moving(
    env: &Env,
    path: &Path,
    make_default: bool,
    fp: &FailPoints,
) -> Result<Registered, StoreError> {
    let spelling = path.to_str().ok_or_else(|| StoreError::PathInvalid {
        path: path.display().to_string(),
        why: "a workspace path must be valid Unicode".to_string(),
    })?;
    let id = std::fs::canonicalize(path).map_or_else(
        |_| Env::workspace_hash(path),
        |canonical| Env::workspace_id(&canonical),
    );
    let key = |p: &str| folder_key(Path::new(p));
    let moved = std::sync::Mutex::new(None);
    let written = edit(env, fp, &|text| {
        let from = moved_from(text, spelling, &id, &key);
        let text = match &from {
            Some(from) => suite_edit::move_path(text, from, spelling, &key)?,
            None => text.to_string(),
        };
        *moved
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = from;
        let text = suite_edit::register(&text, spelling, make_default, &key)?;
        suite_edit::record_id(&text, spelling, &id, &key)
    })
    .await?;
    let moved_from = if written {
        moved
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    } else {
        None
    };
    if written {
        tracing::info!(
            workspace = spelling,
            make_default,
            moved_from = ?moved_from,
            "suite.toml: a workspace registered"
        );
    }
    Ok(Registered {
        written,
        moved_from,
    })
}

/// The registered path, in `text`, of a workspace whose folder is gone and whose id is `id`,
/// when `path` itself isn't registered (ruling R4); `None` otherwise. The default comes first.
fn moved_from(text: &str, path: &str, id: &str, key: &dyn Fn(&str) -> String) -> Option<String> {
    let suite = SuiteToml::parse(text.strip_prefix('\u{feff}').unwrap_or(text)).ok()?;
    let want = key(path);
    let default = suite.default_workspace.as_deref().filter(|p| !p.is_empty());
    let entries = || suite.workspaces.iter().filter(|w| !w.path.is_empty());
    if default.is_some_and(|d| key(d) == want) || entries().any(|w| key(&w.path) == want) {
        return None;
    }
    let recorded = |p: &str| {
        entries()
            .find(|w| key(&w.path) == key(p))
            .and_then(|w| w.id().map(str::to_string))
    };
    default
        .into_iter()
        .chain(entries().map(|w| w.path.as_str()))
        .find(|p| {
            matches!(std::fs::metadata(p), Err(e) if e.kind() == io::ErrorKind::NotFound)
                && registered_id(p, recorded(p).as_deref()) == id
        })
        .map(str::to_string)
}

/// The id of the registered workspace `path` whose folder is gone: `recorded`, the `id` of its
/// `[[workspaces]]` entry, else the hash of the path as registered (made absolute), as
/// `workspaces.list` shows it.
pub fn registered_id(path: &str, recorded: Option<&str>) -> String {
    recorded.map_or_else(
        || {
            let absolute = std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path));
            Env::workspace_hash(&absolute)
        },
        str::to_string,
    )
}

/// Records the workspace id `id` (QA-038) of the folder `path` in its `[[workspaces]]` entry
/// when the entry lacks it or holds another one, and gives a `default_workspace` of `path`
/// without an entry one, as registration does (`suite_edit::record_id`). A folder that isn't
/// registered, or no `suite.toml`, writes nothing. Returns whether the file was written.
///
/// # Errors
/// As [`register_workspace`].
pub async fn record_workspace_id(
    env: &Env,
    path: &Path,
    id: &str,
    fp: &FailPoints,
) -> Result<bool, StoreError> {
    let spelling = path.to_str().ok_or_else(|| StoreError::PathInvalid {
        path: path.display().to_string(),
        why: "a workspace path must be valid Unicode".to_string(),
    })?;
    let key = |p: &str| folder_key(Path::new(p));
    // Only a change is written: an open never creates `suite.toml`, nor the new file from the
    // legacy one, for nothing.
    let file = env.suite_toml_to_read();
    let text = match env.read_suite_toml() {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(error(&file, &e)),
    };
    if suite_edit::record_id(&text, spelling, id, &key).is_ok_and(|new| new == text) {
        return Ok(false);
    }
    let written = edit(env, fp, &|text| {
        suite_edit::record_id(text, spelling, id, &key)
    })
    .await?;
    if written {
        tracing::info!(
            workspace = spelling,
            id,
            "suite.toml: a workspace id recorded"
        );
    }
    Ok(written)
}

/// Sets the workspace id of the workspace folder `ws` to `id` in its `lilith.yaml` (QA-038), as
/// a targeted edit (`yaml_edit`, ARCH-076) that keeps everything else, when the workspace isn't
/// open in a store: at `workspace.create` registering an existing workspace and at
/// `workspace.set_default` (ruling R3), and for a copy's own id (ruling R5). The write is this
/// module's swap (steps 4–6), hash-checked against the text it edited. With `only_if_absent`,
/// a file that has an `id` (valid or not) is left as it is. No `lilith.yaml` writes nothing.
/// Returns whether the file was written.
///
/// # Errors
/// As [`register_workspace`] (`store.io` also for a `lilith.yaml` the edit can't change),
/// naming `lilith.yaml`.
pub async fn set_workspace_file_id(
    ws: &Path,
    id: &str,
    only_if_absent: bool,
    fp: &FailPoints,
) -> Result<bool, StoreError> {
    crate::write_gate::writing(set_workspace_file_id_held(ws, id, only_if_absent, fp)).await
}

/// [`set_workspace_file_id`], under the write gate's permit (ARCH-084).
async fn set_workspace_file_id_held(
    ws: &Path,
    id: &str,
    only_if_absent: bool,
    fp: &FailPoints,
) -> Result<bool, StoreError> {
    use lil_platform::names::WORKSPACE_FILE;
    use lil_schema::workspace_yaml::{WorkspaceIdKey, workspace_id_key};
    use lil_schema::yaml_edit::{self, YamlEdit};

    let file = ws.join(WORKSPACE_FILE);
    let name = WsPath::parse(WORKSPACE_FILE).expect("`lilith.yaml` is a valid relative path");
    let io = |why: String| StoreError::Io {
        path: file.display().to_string(),
        why,
    };
    // The swap's errors name `suite.toml`; these name the workspace file.
    let renamed = |e: StoreError| match e {
        StoreError::Busy(_) => StoreError::Busy(name.clone()),
        StoreError::DiskFull(_) => StoreError::DiskFull(name.clone()),
        StoreError::HashConflict {
            backup,
            cloud_only,
            kept,
            ..
        } => StoreError::HashConflict {
            path: name.clone(),
            backup,
            cloud_only,
            kept,
        },
        e => e,
    };
    let edits = [YamlEdit::SetScalar {
        path: vec!["id".to_string()],
        value: id.to_string(),
    }];
    let mut changed_once = false;
    loop {
        let bytes = match std::fs::read(&file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(renamed(error(&file, &e))),
        };
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| io("the file isn't UTF-8 text, so it was left as it is".to_string()))?;
        if only_if_absent && !matches!(workspace_id_key(text), Ok(WorkspaceIdKey::Absent)) {
            return Ok(false);
        }
        let new = yaml_edit::apply(text, &edits)
            .map_err(|e| io(format!("its `id` can't be set ({e}); it was left as it is")))?;
        if new == text {
            return Ok(false);
        }
        let expected = sha256_hex(&bytes);
        match swap(&file, Some(&expected), new.as_bytes(), fp)
            .await
            .map_err(renamed)?
        {
            Swap::Done => {
                tracing::info!(file = %file.display(), id, "the workspace id was written");
                return Ok(true);
            }
            Swap::Changed if !changed_once => changed_once = true,
            Swap::Changed => {
                return Err(StoreError::HashConflict {
                    path: name,
                    backup: None,
                    cloud_only: false,
                    kept: Vec::new(),
                });
            }
            Swap::Kept(copy) => {
                let kept = copy
                    .file_name()
                    .and_then(|n| WsPath::parse(&n.to_string_lossy()).ok())
                    .into_iter()
                    .collect();
                return Err(StoreError::HashConflict {
                    path: name,
                    backup: None,
                    cloud_only: false,
                    kept,
                });
            }
        }
    }
}

/// Applies `caps` to `[caps]` (`app/caps.set`, CORE-008; `lil_schema::suite_edit::set_caps`):
/// the new keys are written and the legacy ones removed, keeping comments. Returns whether the
/// file was written.
///
/// # Errors
/// As [`register_workspace`], `store.path_invalid` aside.
pub async fn set_caps(
    env: &Env,
    caps: &suite_edit::CapsEdit,
    fp: &FailPoints,
) -> Result<bool, StoreError> {
    let written = edit(env, fp, &|text| suite_edit::set_caps(text, caps)).await?;
    if written {
        tracing::info!("suite.toml: the caps changed");
    }
    Ok(written)
}

/// Applies `desktop` to `[notifications]`, `[jobs]` and `[power]` (`app/desktop.set`, APP-146;
/// `lil_schema::suite_edit::set_desktop`), keeping comments. Returns whether the file was
/// written.
///
/// # Errors
/// As [`register_workspace`], `store.path_invalid` aside.
pub async fn set_desktop(
    env: &Env,
    desktop: &suite_edit::DesktopEdit,
    fp: &FailPoints,
) -> Result<bool, StoreError> {
    let written = edit(env, fp, &|text| suite_edit::set_desktop(text, desktop)).await?;
    if written {
        tracing::info!("suite.toml: the desktop settings changed");
    }
    Ok(written)
}

/// Sets each of `fields` (a key and its string value) in the destination table
/// `[backup.destinations.<id>]` (Appendix L "Destination record";
/// `lil_schema::suite_edit::set_backup_destination`), adding the table when it isn't there and
/// keeping comments and every other key. Returns whether the file was written.
///
/// # Errors
/// As [`register_workspace`], `store.path_invalid` aside.
pub async fn set_backup_destination(
    env: &Env,
    id: &str,
    fields: &[(&str, &str)],
    fp: &FailPoints,
) -> Result<bool, StoreError> {
    let written = edit(env, fp, &|text| {
        suite_edit::set_backup_destination(text, id, fields)
    })
    .await?;
    if written {
        tracing::info!(destination = id, "suite.toml: a backup destination written");
    }
    Ok(written)
}

/// Removes the destination table `[backup.destinations.<id>]` (Appendix L
/// `backup.destination_remove`), keeping everything else. An id that isn't there, or no
/// `suite.toml`, writes nothing. Returns whether the file was written.
///
/// # Errors
/// As [`register_workspace`], `store.path_invalid` aside.
pub async fn remove_backup_destination(
    env: &Env,
    id: &str,
    fp: &FailPoints,
) -> Result<bool, StoreError> {
    // Only a change is written: no file is no destination to remove, and none is made.
    match env.read_suite_toml() {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(error(&env.suite_toml_to_read(), &e)),
    }
    let written = edit(env, fp, &|text| {
        suite_edit::remove_backup_destination(text, id)
    })
    .await?;
    if written {
        tracing::info!(destination = id, "suite.toml: a backup destination removed");
    }
    Ok(written)
}

/// One `suite.toml` edit at a time in this process: every open records its workspace id, and
/// two opens at once would otherwise each see the other's write as an outside change. Another
/// process's write is met by the hash check (module docs, step 4).
static EDITS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The targeted edit `change` of `suite.toml` (module docs, steps 1–6). Returns whether the
/// file was written.
async fn edit(
    env: &Env,
    fp: &FailPoints,
    change: &(dyn Fn(&str) -> Result<String, String> + Sync),
) -> Result<bool, StoreError> {
    crate::write_gate::writing(edit_held(env, fp, change)).await
}

/// [`edit`], under the write gate's permit (ARCH-084).
async fn edit_held(
    env: &Env,
    fp: &FailPoints,
    change: &(dyn Fn(&str) -> Result<String, String> + Sync),
) -> Result<bool, StoreError> {
    let _one_at_a_time = EDITS.lock().await;
    let file = env.suite_toml();
    let mut changed_once = false;
    loop {
        // Read through `read_replaced`: another core's swap of the file is waited out.
        let read = match lil_platform::fs::read_replaced(&file) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(error(&file, &e)),
        };
        // R4: with no new file, a legacy one is the starting text (read only).
        let legacy = match &read {
            Some(_) => None,
            None => read_legacy(env)?,
        };
        let (source, bytes) = match (&read, &legacy) {
            (Some(bytes), _) => (file.as_path(), Some(bytes)),
            (None, Some((path, bytes))) => (path.as_path(), Some(bytes)),
            (None, None) => (file.as_path(), None),
        };
        let text = match bytes {
            None => "",
            Some(bytes) => std::str::from_utf8(bytes).map_err(|_| StoreError::Io {
                path: source.display().to_string(),
                why: "suite.toml isn't UTF-8 text, so it was left as it is".to_string(),
            })?,
        };
        let new = change(text).map_err(|why| StoreError::Io {
            path: source.display().to_string(),
            why: format!("{why}; it was left as it is"),
        })?;
        if read.is_some() && new == text {
            return Ok(false);
        }
        fp.hit("store.suite_toml").map_err(|e| error(&file, &e))?;
        let expected = read.as_deref().map(sha256_hex);
        match swap(&file, expected.as_deref(), new.as_bytes(), fp).await? {
            Swap::Done => {
                tracing::info!(file = %file.display(), "suite.toml written");
                return Ok(true);
            }
            Swap::Changed if !changed_once => {
                changed_once = true;
                tracing::info!(file = %file.display(), "suite.toml changed outside the core; re-reading");
            }
            Swap::Changed => {
                tracing::warn!(answered = true, file = %file.display(), "suite.toml changed outside the core again; not written");
                return Err(StoreError::HashConflict {
                    path: label(),
                    backup: None,
                    cloud_only: false,
                    kept: Vec::new(),
                });
            }
            // Two outside saves met this write: the first is back under the name, the newer
            // one is kept beside it. Neither is overwritten by a retry.
            Swap::Kept(copy) => {
                let kept = copy
                    .file_name()
                    .and_then(|n| WsPath::parse(&n.to_string_lossy()).ok())
                    .into_iter()
                    .collect();
                return Err(StoreError::HashConflict {
                    path: label(),
                    backup: None,
                    cloud_only: false,
                    kept,
                });
            }
        }
    }
}

/// The legacy `suite.toml` and its bytes, when there is no new file and the legacy one exists
/// (`Env::suite_toml_to_read`); `None` otherwise. Only read.
fn read_legacy(env: &Env) -> Result<Option<(PathBuf, Vec<u8>)>, StoreError> {
    let path = env.suite_toml_to_read();
    if path == env.suite_toml() {
        return Ok(None);
    }
    match std::fs::read(&path) {
        Ok(bytes) => {
            tracing::info!(legacy = %path.display(), "no new suite.toml yet; the legacy one is the starting text");
            Ok(Some((path, bytes)))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(error(&path, &e)),
    }
}

/// Why a swap attempt failed.
#[derive(Debug)]
enum SwapError {
    /// Before `suite.toml` changed: nothing to clean up; sharing violations are retried.
    Before(io::Error),
    /// After `ReplaceFileW` moved a version of `suite.toml` into `backup`: that file may hold
    /// the earlier version or an outside one, so it stays and the error names it.
    After { backup: PathBuf, error: io::Error },
}

/// Steps 4–6, retrying sharing violations (and errors 1175/1176, which leave both files under
/// their own names) under the store's budget.
async fn swap(
    file: &Path,
    expected: Option<&str>,
    bytes: &[u8],
    fp: &FailPoints,
) -> Result<Swap, StoreError> {
    let mut backoff = Backoff::new();
    loop {
        match swap_once(file, expected, bytes, fp).await {
            Ok(swap) => return Ok(swap),
            Err(SwapError::Before(e)) if retryable(&e) => {
                if !backoff.wait().await {
                    tracing::warn!(answered = true, file = %file.display(), error = %e, "suite.toml stayed held past the retry budget");
                    return Err(StoreError::Busy(label()));
                }
            }
            Err(SwapError::Before(e)) => return Err(error(file, &e)),
            Err(SwapError::After { backup, error }) => {
                tracing::warn!(answered = true, file = %file.display(), backup = %backup.display(), %error, "a suite.toml swap stopped after the replace; the backup stays");
                return Err(StoreError::Io {
                    path: backup.display().to_string(),
                    why: format!(
                        "writing suite.toml stopped after its replace ({error}); this file \
                         keeps the version of suite.toml that was replaced, which may hold \
                         another program's change, so compare it with suite.toml before you \
                         retry"
                    ),
                });
            }
        }
    }
}

/// Sharing violations and errors 1175/1176 leave every file under its own name: retried.
fn retryable(e: &io::Error) -> bool {
    matches!(
        classify(e),
        RetryClass::SharingViolation | RetryClass::ReplaceRetry
    )
}

/// `op`, retried while [`retryable`], under the store's budget.
async fn retrying<T>(mut op: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut backoff = Backoff::new();
    loop {
        match op() {
            Err(e) if retryable(&e) && backoff.wait().await => {}
            other => return other,
        }
    }
}

/// One attempt at steps 4–6. Small and quick: `suite.toml` is a few lines.
async fn swap_once(
    file: &Path,
    expected: Option<&str>,
    bytes: &[u8],
    fp: &FailPoints,
) -> Result<Swap, SwapError> {
    let before = SwapError::Before;
    let dir = file
        .parent()
        .ok_or_else(|| before(io::Error::other("suite.toml has no folder")))?;
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| before(io::Error::other("suite.toml has no file name")))?;
    fsops::ensure_dir(dir).map_err(before)?;
    // Step 4.
    if hash_of(file).map_err(before)?.as_deref() != expected {
        return Ok(Swap::Changed);
    }
    // Step 5.
    let (pid, n) = (std::process::id(), NEXT_N.fetch_add(2, Ordering::Relaxed));
    let names = Names {
        dir,
        name: &name,
        b1: dir.join(format!(".{name}{BAK_MARKER}{pid}-{n}")),
        b2: dir.join(format!(".{name}{BAK_MARKER}{pid}-{}", n + 1)),
    };
    let temp = fsops::write_temp(dir, &format!(".{name}{TMP_MARKER}{pid}-{n}"), bytes, fp)
        .map_err(before)?;
    let placed = place(file, &temp, &names, expected, &sha256_hex(bytes), fp).await;
    if temp.exists() {
        let _ = remove_temp(&temp);
    }
    placed
}

/// The names beside `suite.toml` for one attempt.
struct Names<'a> {
    dir: &'a Path,
    name: &'a str,
    b1: PathBuf,
    b2: PathBuf,
}

/// Moves `temp` onto `file` and checks the backup (steps 5 and 6). The fail points
/// `store.replace` (just before the replace, or before the create of a new file),
/// `store.after_replace` (just after the replace) and `store.put_back` (after the put-back's
/// replace) are the store's, at the same steps.
async fn place(
    file: &Path,
    temp: &Path,
    names: &Names<'_>,
    expected: Option<&str>,
    new_sha256: &str,
    fp: &FailPoints,
) -> Result<Swap, SwapError> {
    let Some(expected) = expected else {
        fp.hit("store.replace").map_err(SwapError::Before)?;
        return match fsops::move_new(temp, file) {
            Ok(()) => Ok(Swap::Done),
            Err(e) if classify(&e) == RetryClass::TargetExists => Ok(Swap::Changed),
            Err(e) => Err(SwapError::Before(e)),
        };
    };
    let (b1, b2) = (&names.b1, &names.b2);
    let after = |backup: &Path| {
        let backup = backup.to_path_buf();
        move |error| SwapError::After { backup, error }
    };
    fp.hit("store.replace").map_err(SwapError::Before)?;
    match fsops::replace(file, temp, b1) {
        Ok(()) => {}
        // The old file is under the backup name and the new one still under its temp name.
        Err(e) if classify(&e) == RetryClass::ReplacementNotMoved => {
            fsops::move_new(temp, file).map_err(after(b1))?;
        }
        Err(e) => return Err(SwapError::Before(e)),
    }
    fp.hit("store.after_replace").map_err(after(b1))?;
    // Step 6: the backup is removed only if it is exactly what step 4 checked.
    match retrying(|| remove_if_hash(b1, expected)).await {
        Ok(true) => return Ok(Swap::Done),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            tracing::info!(backup = %b1.display(), "the suite.toml backup vanished before it was checked");
            return Ok(Swap::Done);
        }
        Err(e) => return Err(after(b1)(e)),
        Ok(false) => {}
    }
    // An outside edit landed between the check and the replace: it goes back under its name,
    // and the target (this core's bytes, or a newer outside save) goes to the second backup.
    tracing::info!(file = %file.display(), "an outside edit landed during a suite.toml write; putting it back");
    match retrying(|| fsops::replace(file, b1, b2)).await {
        Ok(()) => {}
        // The target went to the second backup; the outside edit is still in the first.
        Err(e) if classify(&e) == RetryClass::ReplacementNotMoved => {
            fsops::move_new(b1, file).map_err(after(b1))?;
        }
        Err(e) => return Err(after(b1)(e)),
    }
    fp.hit("store.put_back").map_err(after(b2))?;
    // The second backup is deleted only if it holds this core's bytes; anything else is a
    // newer outside save, kept beside the file (Task 6's put-back rule).
    match retrying(|| remove_if_hash(b2, new_sha256)).await {
        Ok(true) => Ok(Swap::Changed),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Swap::Changed),
        Ok(false) => {
            let stamp = lil_schema::time::compact(now_secs());
            let kept = retrying(|| set_aside(b2, names.dir, names.name, &stamp))
                .await
                .map_err(after(b2))?;
            tracing::info!(kept = %kept.display(), "a newer outside save of suite.toml met the put-back; kept beside it");
            Ok(Swap::Kept(kept))
        }
        Err(e) => Err(after(b2)(e)),
    }
}

/// Seconds since the Unix epoch, UTC.
fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// The SHA-256 of the file at `path`, `None` when there is none.
fn hash_of(path: &Path) -> io::Result<Option<String>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(sha256_hex(&bytes))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn label() -> WsPath {
    WsPath::parse(LABEL).expect("`suite.toml` is a valid relative path")
}

/// The store error for an I/O error on `suite.toml`.
fn error(file: &Path, e: &io::Error) -> StoreError {
    match classify(e) {
        RetryClass::SharingViolation => StoreError::Busy(label()),
        RetryClass::DiskFull => StoreError::DiskFull(label()),
        _ => StoreError::Io {
            path: file.display().to_string(),
            why: e.to_string(),
        },
    }
}
