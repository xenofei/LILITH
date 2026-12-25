//! Which workspace a session works in (ARCH-030 on the core side, ARCH-090, CORE-007):
//! infrastructure, not a CORE-014 module.
//!
//! A hello names a workspace by its id (`Env::workspace_id`, QA-038): the `id` of its
//! `lilith.yaml` when valid, else the 16-hex hash of its canonical path; or it says `"none"`.
//! The core serves only the default workspace of `suite.toml` (owner decision 2): another
//! registered workspace is `workspace.unsupported`, with the way to make it the default;
//! anything else is `workspace.unknown`, and so is an id two registered folders claim.
//!
//! Before a workspace is used, the harness guard sees its path (`check_workspace`), so a core
//! on a test channel never opens a workspace registered in a real `suite.toml` (QA-040).
//!
//! [`WorkspaceHub`] opens a workspace once per id (ARCH-028, CORE-005): `core.lock`, its
//! `state.db`, its [`Store`] and the store's recovery, and the orphan list. The core that
//! takes `<ws>\.lilith\core.lock`, and also the legacy workspace data folder's `core.lock`
//! when that folder exists (D4, [`take_core_locks`]), serves the workspace
//! [`Access::ReadWrite`]. So a core from before the rename and this one never both write to a
//! workspace, whichever starts first. Every other core serves it [`Access::ReadOnly`]: read
//! tools work, write tools get
//! `workspace.read_only`, and its `state.db` is never written (an in-memory one stands in when
//! there is none on disk).
//!
//! When the default changes, the hub lets go of the old default ([`WorkspaceHub::close`]): it
//! closes once no call holds it, and until then an open in the same core takes it back as it
//! is, so this core's own running idempotency rows are never released by a reopen.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use futures_util::future::BoxFuture;
use lil_platform::fs::{LockedFile, PLACEHOLDER_ATTRIBUTES, Probe};
use lil_platform::names::{LEGACY_WORKSPACE_DIR, WORKSPACE_DIR};
use lil_platform::paths::{folder_key, strip_verbatim};
use lil_platform::{Clock, Env, IdSource, check_workspace};
use lil_protocol::codes::{
    CORE_BUG, CORE_DRAINING, CORE_UPKEEP_FAILED, INDEX_UNAVAILABLE, STATE_UNAVAILABLE,
    STORE_FILE_UNUSABLE, STORE_IO, STORE_ORPHAN, WORKSPACE_READ_ONLY, WORKSPACE_UNKNOWN,
    WORKSPACE_UNSUPPORTED,
};
use lil_protocol::{AgentHint, ErrorBody, Fix, NO_WORKSPACE, UiAction};
use lil_schema::SuiteToml;
use lil_schema::workspace_yaml::{WorkspaceIdKey, workspace_id_key};
use lil_schema::yaml_edit::YamlEdit;
use serde_json::{Value, json};
use tokio::sync::{OnceCell, watch};

use crate::events::{CORE_PROCESS, EventBus, FailureLatch, Op, PlaceComponent, PlacedSink, panics};
use crate::index::{Index, IndexError};
pub use crate::state::WorkspaceRef;
use crate::state::{StateDb, StateError, StateRegistry};
pub use crate::store::Access;
use crate::store::{
    FailPoints, OrphanWalk, PurgedAsset, PutBack, Store, Writer, WsPath, fsops, record_workspace_id,
};
use crate::watch::{WatchConfig, Watcher};

/// The UI action and the tool that make another workspace the default (`lil workspace use`).
pub const SET_DEFAULT_ACTION: &str = "workspace.set_default";

/// `FILE_ATTRIBUTE_PINNED` and `FILE_ATTRIBUTE_UNPINNED` (winnt.h): cloud-files states a
/// synced folder carries besides the placeholder attributes.
const CLOUD_PIN_ATTRIBUTES: u32 = 0x0008_0000 | 0x0010_0000;

/// Test channels only: a file each workspace open waits for once it holds the workspace's
/// locks, before it opens its `state.db`, having made `<file>.reached`; a call that joins an
/// open still running makes `<file>.joined`. So a test holds an open mid-way and sees a call
/// wait on it.
pub const ENV_TEST_OPEN_GATE: &str = "LIL_TEST_OPEN_GATE";

/// The warning for a folder on a network or cloud-synced volume.
pub const NETWORK_WARNING: &str = "This folder is on a network or cloud-synced volume. A sync \
    client can change files there behind LILITH's back, and file IDs there aren't \
    trusted, so changes are found by size and time. A local disk is safer for a workspace.";

/// The warning for a volume without stable file IDs.
pub const NO_FILE_IDS_WARNING: &str = "This volume can't track files by ID, so changes are \
    found by size and time, and a file changed in the last 2 seconds is hashed again.";

/// Whether the folder `path` is on a network or cloud-synced volume (OPS-061): the volume is
/// remote or a cloud sync root, or the folder carries the cloud-files attributes. `None` when the
/// volume's facts or the folder's attributes can't be read and the other doesn't say that it is.
/// The diagnostics bundle's save step (`diagnostics.bundle_destination`) asks it; the workspace
/// check asks it too, and an open's warnings ([`volume_warnings`]) make the same test, taking what
/// they can't read as not synced.
pub(crate) fn synced(probe: &dyn Probe, path: &Path) -> Option<bool> {
    let volume = probe.volume_info(path).map(|i| volume_synced(&i));
    let folder = cloud_attributes(probe, path);
    if matches!(volume, Ok(true)) || matches!(folder, Ok(true)) {
        return Some(true);
    }
    (volume.is_ok() && folder.is_ok()).then_some(false)
}

fn volume_synced(info: &lil_platform::fs::VolumeInfo) -> bool {
    info.remote || info.cloud_sync_root
}

/// Whether the folder `path` carries the cloud-files attributes.
fn cloud_attributes(probe: &dyn Probe, path: &Path) -> std::io::Result<bool> {
    let attributes = probe.identity(path)?.attributes;
    Ok(attributes & (PLACEHOLDER_ATTRIBUTES | CLOUD_PIN_ATTRIBUTES) != 0)
}

/// The volume check's warnings for the workspace folder `path` (Review Focus 4), which
/// `workspace.create`, `workspace.set_default` and every open run.
pub(crate) fn volume_warnings(probe: &dyn Probe, path: &Path) -> Vec<String> {
    let info = probe.volume_info(path);
    let synced =
        info.as_ref().is_ok_and(volume_synced) || cloud_attributes(probe, path).unwrap_or(false);
    let no_ids = match &info {
        Ok(info) => {
            !(info.fs_name.eq_ignore_ascii_case("NTFS")
                || info.fs_name.eq_ignore_ascii_case("ReFS"))
        }
        Err(e) => {
            tracing::info!(folder = %path.display(), error = %e, "the volume facts can't be read; it is served without stable IDs");
            true
        }
    };
    let mut warnings = Vec::new();
    if synced {
        warnings.push(NETWORK_WARNING.to_string());
    }
    if no_ids {
        warnings.push(NO_FILE_IDS_WARNING.to_string());
    }
    warnings
}

/// Resolves the `workspace` of a hello: `"none"` is `None`; the id of the default workspace
/// is that workspace.
///
/// # Errors
/// - `workspace.unsupported`: the id of another registered workspace; the message names the
///   default workspace and how to switch;
/// - `workspace.unknown`: any other id, including a registered workspace whose folder is gone,
///   and an id two registered folders claim (ruling R5): the message names both, and the core
///   never guesses.
///
/// # Panics
/// When the harness guard is armed and the workspace is registered in a real `suite.toml`
/// (QA-040).
pub fn resolve_workspace(
    env: &Env,
    requested: &str,
    trace_id: &str,
) -> Result<Option<WorkspaceRef>, ErrorBody> {
    if requested == NO_WORKSPACE {
        return Ok(None);
    }
    let unknown = |why: &str| {
        ErrorBody::new(
            &WORKSPACE_UNKNOWN,
            format!("The workspace {requested} is not one this core knows: {why}."),
            trace_id,
        )
    };
    let file = env.suite_toml_to_read();
    let suite = match env.read_suite_toml() {
        Ok(text) => match SuiteToml::parse(&text) {
            Ok(suite) => suite,
            Err(e) => {
                tracing::warn!(answered = true, file = %file.display(), error = %e, "suite.toml is not valid");
                return Err(unknown(
                    "the workspace registry (suite.toml) cannot be read",
                ));
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(unknown("no workspace is registered"));
        }
        Err(e) => {
            tracing::warn!(answered = true, file = %file.display(), error = %e, "cannot read suite.toml");
            return Err(unknown(
                "the workspace registry (suite.toml) cannot be read",
            ));
        }
    };

    // Every registered folder with the id, once per folder, the default first.
    let default = suite.default_workspace.as_deref().filter(|p| !p.is_empty());
    let mut seen = HashSet::new();
    let claims: Vec<(&str, PathBuf)> = default
        .into_iter()
        .chain(
            suite
                .workspaces
                .iter()
                .map(|w| w.path.as_str())
                .filter(|p| !p.is_empty()),
        )
        .filter_map(|p| {
            let (id, canonical) = id_of(Path::new(p))?;
            (id == requested && seen.insert(folder_key(&canonical))).then_some((p, canonical))
        })
        .collect();
    match claims.as_slice() {
        [] => Err(unknown(
            "it is not a registered workspace, or its folder no longer exists",
        )),
        [(_, a), (_, b), ..] => {
            tracing::warn!(answered = true, id = requested, first = %a.display(), second = %b.display(), "two registered workspace folders claim one id");
            Err(unknown(&format!(
                "two registered folders claim it, \"{}\" and \"{}\"; remove the `id` line \
                 from one of their lilith.yaml files, and that folder takes its own id",
                a.display(),
                b.display()
            )))
        }
        [(path, canonical)] if Some(*path) == default => {
            // The guard sees the path as registered and as resolved (it compares text).
            check_workspace(Path::new(path));
            check_workspace(canonical);
            Ok(Some(WorkspaceRef {
                id: requested.to_string(),
                path: canonical.clone(),
            }))
        }
        [(path, _)] => Err(unsupported(default, path, trace_id)),
    }
}

/// `workspace.unsupported` for the registered workspace at `requested` (owner decision 2,
/// QA-003): the message names the default workspace and says how to switch, with the path
/// quoted (`lil workspace use "<path>"`); the fix is the UI action and the agent hint
/// `workspace.set_default {path}`.
pub(crate) fn unsupported(default: Option<&str>, requested: &str, trace_id: &str) -> ErrorBody {
    let serves = match default {
        Some(default) => format!("This core serves only the default workspace, \"{default}\"."),
        None => "This core serves only the default workspace, and none is set.".to_string(),
    };
    ErrorBody {
        fix: Some(Fix {
            ui_action: UiAction {
                id: SET_DEFAULT_ACTION.to_string(),
                label: format!("Use {requested} as the default workspace"),
            },
            agent_hint: Some(AgentHint {
                tool: SET_DEFAULT_ACTION.to_string(),
                arguments: json!({ "path": requested }),
            }),
            user_hint: None,
        }),
        ..ErrorBody::new(
            &WORKSPACE_UNSUPPORTED,
            format!(
                "{serves} To use \"{requested}\" instead, make it the default with `lil workspace use \"{requested}\"`."
            ),
            trace_id,
        )
    }
}

/// The id of the workspace at `path` and its canonical path without `\\?\`, or `None` if its
/// folder does not exist.
fn id_of(path: &Path) -> Option<(String, PathBuf)> {
    let canonical = std::fs::canonicalize(path).ok()?;
    if !canonical.is_dir() {
        return None;
    }
    let id = Env::workspace_id(&canonical);
    // Shown as `hello.workspace.path`: the prefix goes, the case stays (never `folder_key`).
    Some((id, strip_verbatim(&canonical)))
}

// ---------------------------------------------------------------------------------------------
// Open workspaces (ARCH-028).
// ---------------------------------------------------------------------------------------------

/// A workspace this core serves: what [`WorkspaceHub::open`] set up, shared by every call.
/// `core.lock` (read-write only) is held until the hub closes it, or until the last reference
/// goes: once the hub has let go of it ([`WorkspaceHub::close`]), the last call that holds it
/// closes its `state.db` and releases `core.lock` as it drops it.
pub struct OpenWorkspace {
    pub ws: WorkspaceRef,
    pub access: Access,
    pub state: Arc<StateDb>,
    pub store: Arc<Store>,
    /// The workspace's index and the store's change sink: `index.db` in the workspace's local
    /// folder when read-write, SQLite `:memory:` when read-only (ARCH-028, ARCH-097, CORE-005).
    pub index: Arc<Index>,
    /// The workspace's local data folder (ARCH-097), as the thumbnail cache finds it:
    /// `Env::workspace_local_dir_for_canonical` of `ws.path`; `None` when it can't be told. It
    /// holds the pick log (CORE-176).
    pub local_dir: Option<PathBuf>,
    /// The watcher (read-write only; ARCH-079, ARCH-083): fed by `ReadDirectoryChangesW`, or
    /// without a folder watch where watching is unsupported (`lil notify` and the git pause
    /// still work then).
    pub watch: Option<Arc<Watcher>>,
    /// The orphans listed at open (CORE-038).
    pub orphans: Vec<WsPath>,
    /// Both `core.lock`s (D4), held while the workspace is open read-write.
    lock: Mutex<Option<CoreLocks>>,
    /// Closes the workspace's databases when it is dropped.
    states: Arc<StateRegistry>,
    /// Set once the workspace is closed; a drop then does nothing more.
    shut: Arc<AtomicBool>,
    /// Dropped last, after the drop has closed everything: the hub waits for it before it
    /// opens the workspace anew ([`WorkspaceHub::open`]).
    gone: watch::Sender<()>,
}

impl std::fmt::Debug for OpenWorkspace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenWorkspace")
            .field("ws", &self.ws)
            .field("access", &self.access)
            .field("orphans", &self.orphans)
            .finish_non_exhaustive()
    }
}

impl OpenWorkspace {
    /// Closes the workspace now: its `state.db` (its queued jobs run first), then `core.lock`.
    /// A blocking call; closing again does nothing.
    fn close_now(&self) {
        if self.shut.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(watch) = &self.watch {
            watch.stop();
        }
        self.index.close();
        self.states.close_workspace(&self.ws.id);
        drop(lock(&self.lock).take());
        tracing::info!(workspace = %self.ws.path.display(), "workspace closed");
    }
}

impl Drop for OpenWorkspace {
    /// The last reference closes the workspace (a short blocking call: the `state.db` actor
    /// finishes its queued jobs), so a call that held a workspace the hub let go of releases
    /// `core.lock` before its response is sent.
    fn drop(&mut self) {
        self.close_now();
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The lock file's name in a workspace data folder (ARCH-028).
pub const CORE_LOCK: &str = "core.lock";

/// The `done_once` row of the open step that names old trust records' sources by file name
/// (plan 4c follow-up 3; `Store::name_trust_refs`).
pub const TRUST_REF_NAMES: &str = "trust_ref_names";

/// `FILE_ATTRIBUTE_DIRECTORY`.
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
/// `ERROR_SHARING_VIOLATION`: a lock file another program holds with delete access.
const ERROR_SHARING_VIOLATION: i32 = 32;

/// The workspace locks a read-write core holds (D4): `.lilith\core.lock`, and the legacy
/// folder's `core.lock` when that folder exists. Dropping it releases both.
#[derive(Debug)]
pub struct CoreLocks {
    _new: LockedFile,
    _legacy: Option<LockedFile>,
}

/// A `core.lock` that can't be opened: its workspace-relative path and the error.
#[derive(Debug)]
pub struct LockError {
    pub file: PathBuf,
    pub error: std::io::Error,
}

/// Takes the workspace's locks for a read-write open (D4), in this order:
/// 1. creates `.lilith\` if needed and takes `.lilith\core.lock`; held elsewhere → `None`;
/// 2. when the legacy workspace data folder exists (`probe.identity`), takes its `core.lock`,
///    the one a core from before the rename takes. Held elsewhere → `None`, and the new lock is
///    released at once, so it doesn't keep a later core from serving once the other holder is
///    gone. When whether that folder exists can't be read (any error but a missing path), also
///    `None`: never read-write without knowing (fail closed).
///
/// `Some` only when every lock is held: only then may the core write. The legacy folder is
/// never created; its lock file is created if missing, the one write under the old name
/// (the R4 carve-out). Both locks are try-locks, so two cores never wait on each other. Each
/// lock file is held open without delete sharing (`try_lock_exclusive`), so while it is held
/// it can't be deleted or renamed away and a second core always finds the held lock. A lock
/// file another program holds open with delete access (error 32) counts as held elsewhere,
/// with a warning naming the file.
///
/// # Errors
/// A lock file that can't be opened, with its workspace-relative path.
pub fn take_core_locks(
    root: &Path,
    probe: &dyn Probe,
    diagnostics: &PlacedSink,
) -> Result<Option<CoreLocks>, LockError> {
    let take = |dir: &str| {
        let file = Path::new(dir).join(CORE_LOCK);
        match fsops::lock_exclusive(&root.join(&file)) {
            Ok(taken) => Ok(taken),
            // Another program holds the file with delete access (or with no sharing): held
            // elsewhere, never an open error.
            Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION) => {
                tracing::warn!(workspace = %root.display(), file = %file.display(), error = %e, "the workspace is served read-only: another program has its lock file open with delete access; close it to serve the workspace read-write");
                diagnostics.report(
                    &WORKSPACE_READ_ONLY, Op::of("workspace.lock"),
                    &format!("The workspace is served read-only: another program has its lock file open; close that program to serve the workspace read-write. The lock file: {}", file.display()),
                    json!({"file": file.display().to_string(), "error": e.to_string()}),
                );
                Ok(None)
            }
            Err(error) => Err(LockError { file, error }),
        }
    };
    fsops::ensure_dir(&root.join(WORKSPACE_DIR)).map_err(|error| LockError {
        file: Path::new(WORKSPACE_DIR).join(CORE_LOCK),
        error,
    })?;
    let Some(new) = take(WORKSPACE_DIR)? else {
        return Ok(None);
    };
    // Whether the legacy folder is there, by `probe.identity` (attributes only). Only a missing
    // one means no legacy lock; any other error is never read-write (fail closed), and the new
    // lock goes as it does when the legacy one is held.
    let legacy_dir = root.join(LEGACY_WORKSPACE_DIR);
    let legacy_is_folder = match probe.identity(&legacy_dir) {
        Ok(id) => id.attributes & FILE_ATTRIBUTE_DIRECTORY != 0,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            false
        }
        Err(e) => {
            let file = Path::new(LEGACY_WORKSPACE_DIR).join(CORE_LOCK);
            tracing::warn!(workspace = %root.display(), file = %file.display(), error = %e, "the workspace is served read-only: whether the legacy workspace data folder exists can't be read, so its lock file can't be taken");
            diagnostics.report(
                &WORKSPACE_READ_ONLY, Op::of("workspace.lock"),
                &format!("The workspace is served read-only: whether its old data folder exists can't be read, so its lock file can't be taken. The lock file: {}", file.display()),
                json!({"file": file.display().to_string(), "error": e.to_string()}),
            );
            return Ok(None);
        }
    };
    let legacy = if legacy_is_folder {
        match take(LEGACY_WORKSPACE_DIR)? {
            Some(held) => Some(held),
            None => return Ok(None),
        }
    } else {
        None
    };
    // Every lock is held, so the workspace is read-write now: that verifies at once.
    diagnostics.passed(&WORKSPACE_READ_ONLY, Op::of("workspace.lock"));
    Ok(Some(CoreLocks {
        _new: new,
        _legacy: legacy,
    }))
}

/// A workspace the hub let go of while calls still held it.
struct Closing {
    open: Weak<OpenWorkspace>,
    /// Closed once the workspace's drop has finished closing it.
    gone: watch::Receiver<()>,
}

/// The open workspaces, one once-cell per id, those let go of while still in use, and whether
/// the hub has closed.
#[derive(Default)]
struct Opens {
    cells: HashMap<String, Arc<OnceCell<Arc<OpenWorkspace>>>>,
    closing: HashMap<String, Closing>,
    closed: bool,
}

/// Opens and closes the workspaces this core serves (ARCH-028), and knows the default one.
pub struct WorkspaceHub {
    env: Env,
    states: Arc<StateRegistry>,
    events: Arc<EventBus>,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdSource>,
    failpoints: Arc<FailPoints>,
    probe: Arc<dyn Probe>,
    /// The watchers' knobs.
    watch: WatchConfig,
    /// The default workspace of `suite.toml`, as last read.
    default: Mutex<Option<WorkspaceRef>>,
    /// Whether its `lilith.yaml` said the default's id when it was last read
    /// ([`Env::read_workspace_id`]).
    default_id_read: AtomicBool,
    opens: Mutex<Opens>,
    /// Given the deleted assets each maintenance pass purged (`set_purged_assets_hook`); read
    /// at purge time, so it applies to workspaces opened before it was set too.
    purged_assets_hook: Arc<Mutex<Option<PurgedAssetsHook>>>,
    /// Given the orphans each read-write open's recovery put back (`set_put_back_hook`).
    put_back_hook: Mutex<Option<PutBackHook>>,
    /// Asked, before each read-write open's recovery, what it must not put back again
    /// (`set_undone_put_backs_hook`).
    undone_put_backs_hook: Mutex<Option<UndonePutBacksHook>>,
    /// Given each workspace once it is open (`set_opened_hook`).
    opened_hook: Mutex<Option<OpenedHook>>,
    /// Given each workspace opened read-write, before it serves anything (`set_keys_hook`).
    keys_hook: Mutex<Option<KeysHook>>,
}

/// Given, after a read-write open's recovery put orphans back (CORE-038, PDF-R19:
/// [`RecoveryReport::put_back`](crate::store::RecoveryReport)), the workspace and those
/// put-backs. The server sets it (`WorkspaceHub::set_put_back_hook`): Diagnostics records them
/// as a fix run you can undo.
pub type PutBackHook = Arc<dyn Fn(&WorkspaceRef, Vec<PutBack>) + Send + Sync>;

/// Gives the put-backs of the workspace you undid, or `None` when Diagnostics, which keeps
/// their fix runs, can't record one now (`Store::with_undone_put_backs`); and since when it
/// knows them, when earlier ones were lost (`Store::with_undone_known_since`). The server sets
/// it (`WorkspaceHub::set_undone_put_backs_hook`).
pub type UndonePutBacksHook =
    Arc<dyn Fn(&WorkspaceRef) -> (Option<Vec<PutBack>>, Option<i64>) + Send + Sync>;

/// Given each workspace the hub opens read-write, with its own open `state.db`, at step 3a of
/// the open, before the workspace serves anything: the backups release there the keys still
/// pending of new drives' adds undone while it wasn't open read-write here
/// (`Backups::release_pending`, Appendix L "The recovery sheet"). The open waits for its
/// future; nothing it does fails or changes the open. The server sets it
/// (`WorkspaceHub::set_keys_hook`).
pub type KeysHook =
    Arc<dyn Fn(String, Arc<StateDb>) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// Given each workspace the hub opens, once it is open: the integrity pass notes its database,
/// whose 14 days without a whole check count from then (OPS-109). The server sets it
/// (`WorkspaceHub::set_opened_hook`); it must not block.
pub type OpenedHook = Arc<dyn Fn(&OpenWorkspace) + Send + Sync>;

/// Given, after a maintenance pass of a read-write workspace purged deleted assets
/// ([`MaintenanceReport::purged_assets`](crate::store::MaintenanceReport)), the workspace's
/// store, its local data folder (`OpenWorkspace::local_dir`) and those assets. The server sets
/// it (`WorkspaceHub::set_purged_assets_hook`): the pick log's clean-up (CORE-176). The
/// maintenance task waits for its future before the next pass.
pub type PurgedAssetsHook = Arc<
    dyn Fn(Arc<Store>, PathBuf, Vec<PurgedAsset>) -> Pin<Box<dyn Future<Output = ()> + Send>>
        + Send
        + Sync,
>;

impl std::fmt::Debug for WorkspaceHub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkspaceHub")
            .field("default", &*lock(&self.default))
            .finish_non_exhaustive()
    }
}

impl WorkspaceHub {
    /// A hub that has opened nothing yet; it reads the default workspace from `suite.toml`.
    #[allow(
        clippy::too_many_arguments,
        reason = "plan 2b Task 11's signature: Task 10's seven parameters plus the watcher's config"
    )]
    pub fn new(
        env: Env,
        states: Arc<StateRegistry>,
        events: Arc<EventBus>,
        clock: Arc<dyn Clock>,
        ids: Arc<dyn IdSource>,
        failpoints: Arc<FailPoints>,
        probe: Arc<dyn Probe>,
        watch: WatchConfig,
    ) -> Arc<WorkspaceHub> {
        let hub = Arc::new(WorkspaceHub {
            env,
            states,
            events,
            clock,
            ids,
            failpoints,
            probe,
            watch,
            default: Mutex::new(None),
            default_id_read: AtomicBool::new(false),
            opens: Mutex::new(Opens::default()),
            purged_assets_hook: Arc::new(Mutex::new(None)),
            put_back_hook: Mutex::new(None),
            undone_put_backs_hook: Mutex::new(None),
            opened_hook: Mutex::new(None),
            keys_hook: Mutex::new(None),
        });
        hub.refresh_default();
        hub
    }

    /// Sets the hook each maintenance pass hands the deleted assets it purged to.
    pub fn set_purged_assets_hook(&self, hook: PurgedAssetsHook) {
        *lock(&self.purged_assets_hook) = Some(hook);
    }

    /// Sets the hook given each workspace once it is open; it doesn't see those already open.
    pub fn set_opened_hook(&self, hook: OpenedHook) {
        *lock(&self.opened_hook) = Some(hook);
    }

    /// Sets the hook given each workspace opened read-write before it serves; it doesn't see
    /// those already open.
    pub fn set_keys_hook(&self, hook: KeysHook) {
        *lock(&self.keys_hook) = Some(hook);
    }

    /// The core's paths.
    pub fn env(&self) -> &Env {
        &self.env
    }

    /// The core's databases.
    pub fn states(&self) -> &Arc<StateRegistry> {
        &self.states
    }

    /// The fail points of the workspace stores and of `suite.toml` writes.
    pub fn failpoints(&self) -> &Arc<FailPoints> {
        &self.failpoints
    }

    /// The core's event bus, and with it the reporting route.
    pub fn events(&self) -> &Arc<EventBus> {
        &self.events
    }

    /// The core's clock.
    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    /// The core's id source.
    pub fn ids(&self) -> &Arc<dyn IdSource> {
        &self.ids
    }

    /// Sets the hook each read-write open hands the orphans its recovery put back to.
    pub fn set_put_back_hook(&self, hook: PutBackHook) {
        *lock(&self.put_back_hook) = Some(hook);
    }

    /// Sets the hook that says which put-backs a read-write open's recovery doesn't repeat.
    pub fn set_undone_put_backs_hook(&self, hook: UndonePutBacksHook) {
        *lock(&self.undone_put_backs_hook) = Some(hook);
    }

    /// The id of the default workspace, as last read from `suite.toml`.
    pub fn default_id(&self) -> Option<String> {
        lock(&self.default).as_ref().map(|w| w.id.clone())
    }

    /// The workspaces open now (never opens one).
    pub fn opened(&self) -> Vec<Arc<OpenWorkspace>> {
        lock(&self.opens)
            .cells
            .values()
            .filter_map(|c| c.get().cloned())
            .collect()
    }

    /// The ids of the workspaces the core looks at: the default, and those that are open or being
    /// opened right now; one whose open failed is neither. `None` when that can't be told: no
    /// default workspace, or one whose `lilith.yaml` didn't say its id.
    pub fn looked_at(&self) -> Option<BTreeSet<String>> {
        let default = self.default_id()?;
        if !self.default_id_read.load(Ordering::SeqCst) {
            return None;
        }
        let opens = lock(&self.opens);
        // An open that runs holds its cell; a failed one leaves it empty.
        let looked_at = |c: &Arc<OnceCell<_>>| c.initialized() || Arc::strong_count(c) > 1;
        let open = opens.cells.iter().filter(|(_, c)| looked_at(c));
        let mut ids: BTreeSet<String> = open.map(|(id, _)| id.clone()).collect();
        ids.insert(default);
        Some(ids)
    }

    /// The default workspace, as last read from `suite.toml`.
    pub fn default_ref(&self) -> Option<WorkspaceRef> {
        lock(&self.default).clone()
    }

    /// Re-reads the default workspace from `suite.toml`. No file, a file that doesn't parse
    /// or a default whose folder is gone is no default.
    pub fn refresh_default(&self) {
        let found = default_of(&self.env);
        let read = found
            .as_ref()
            .is_some_and(|w| Env::read_workspace_id(&w.path).as_ref() == Some(&w.id));
        let mut default = lock(&self.default);
        self.default_id_read.store(read, Ordering::SeqCst);
        *default = found;
    }

    /// `workspace.unsupported` for a session in `ws`, which is not the default workspace
    /// (owner decision 2), with the way to make it the default.
    pub fn unsupported(&self, ws: &WorkspaceRef, trace_id: &str) -> ErrorBody {
        let default = self.default_ref().map(|d| d.path.display().to_string());
        unsupported(default.as_deref(), &ws.path.display().to_string(), trace_id)
    }

    /// The open workspace `ws`, opened on first use: one open per id, behind a once-cell, so
    /// concurrent first calls share it. A failed open is retried by the next call. The errors
    /// carry an empty trace id; the caller sets its own.
    ///
    /// A workspace the hub let go of ([`WorkspaceHub::close`]) while calls still hold it is
    /// taken back as it is: the same `core.lock`, `state.db` and running idempotency rows, so a
    /// reopen in the same core never releases this core's own in-flight calls. Once its last
    /// holder has closed it, a new open waits for that close to finish before it starts.
    ///
    /// The open, in order:
    /// 1. `check_workspace` (the harness guard, QA-040);
    /// 2. `<ws>\.lilith\` and its `core.lock`, then the legacy folder's `core.lock` when that
    ///    folder exists ([`take_core_locks`]): every lock taken → [`Access::ReadWrite`], one
    ///    held by another core → [`Access::ReadOnly`];
    /// 3. the workspace `state.db` for that access: only a read-write open, which holds every
    ///    lock, copies a legacy `state.db` forward (D3);
    ///    3a. read-write only, the keys still pending of new backup drives' adds made in this
    ///    workspace and undone while it wasn't open read-write here (Appendix L "The recovery
    ///    sheet"): the keys hook ([`KeysHook`]) releases them through this `state.db`, or,
    ///    where it can't, refuses their replays, so no call is ever answered with an undone
    ///    add's stored `ok`. Nothing it does fails or degrades the open. Read-only, they stay
    ///    pending. The fail point `workspace.pending_keys_released` comes after this step,
    ///    either access (a test runs code there; an error changes nothing);
    /// 4. the store, and its `recover()` (read-write only); its `maintenance()` then starts in
    ///    the background and runs every [`MAINTENANCE_PERIOD`] while the workspace stays open;
    ///    4a. the workspace id (QA-038, [`WorkspaceHub::record_id`]): read-write, a
    ///    `lilith.yaml` without `id` gets the workspace's id through the store, as a targeted
    ///    edit; a malformed `id` is logged and left as it is; and, either access, the id is
    ///    recorded in the workspace's `suite.toml` entry when that lacks it or holds another;
    /// 5. the orphans, published once on the `workspace` topic as
    ///    `{kind: "orphans", paths}` when there are any. Read-write, the conflict copies come
    ///    from recovery's walk, so the open walks the tree once before the index's own walk
    ///    (plan-2b Minor 9); read-only, `orphans()` walks it;
    ///    5a. the volume check (`workspace.create`'s, Review Focus 4), read-write and read-only
    ///    alike: its warnings, when there are any, are logged and published once on the
    ///    `workspace` topic as `{kind: "volume_warning", id, path, warnings}`;
    /// 6. the index (`index.db` read-write, in memory read-only), set as the store's change
    ///    sink; then (read-write only) the one-time naming of old trust records' sources
    ///    (`Store::name_trust_refs`, [`TRUST_REF_NAMES`]), which never fails the open;
    /// 7. the watcher (read-write only): the fail point `watch.start` comes just before it.
    ///    Where the folder can't be watched, the workspace is served without a folder watch
    ///    and `{kind:"watcher_unavailable", reason}` is published on `workspace`;
    /// 8. the index's first reconcile (or cold rebuild) starts in the background, so the open
    ///    doesn't wait for it; the read tools do ([`Index::ready`]). Its background
    ///    verification then runs every [`VERIFY_PERIOD`], and hands its mismatches to the
    ///    watcher.
    ///
    /// # Errors
    /// `store.io` when `core.lock` can't be opened, `state.unavailable` when the `state.db`
    /// can't, and `core.draining` once the hub has closed.
    ///
    /// # Panics
    /// When the harness guard is armed and `ws` is registered in a real `suite.toml`.
    pub async fn open(&self, ws: &WorkspaceRef) -> Result<Arc<OpenWorkspace>, ErrorBody> {
        let (cell, wait) = {
            let mut opens = lock(&self.opens);
            if opens.closed {
                return Err(ErrorBody::new(
                    &CORE_DRAINING,
                    "The core is shutting down. Retry with the same idempotency key once it runs \
                     again.",
                    "",
                ));
            }
            let mut wait = None;
            if !opens.cells.contains_key(&ws.id)
                && let Some(closing) = opens.closing.remove(&ws.id)
            {
                if let Some(live) = closing.open.upgrade() {
                    tracing::info!(workspace = %ws.path.display(), "a workspace still in use is taken back");
                    let cell = Arc::new(OnceCell::new_with(Some(live.clone())));
                    opens.cells.insert(ws.id.clone(), cell);
                    return Ok(live);
                }
                wait = Some(closing.gone);
            }
            (opens.cells.entry(ws.id.clone()).or_default().clone(), wait)
        };
        if !cell.initialized()
            && let Some(gate) = test_open_gate(&self.env)
            && beside(&gate, ".reached").exists()
        {
            test_gate_mark(&gate, ".joined");
        }
        let opened = cell.get_or_try_init(|| async move {
            if let Some(mut gone) = wait {
                // Ends (with an error) once the last holder's drop has closed everything.
                let _ = gone.changed().await;
            }
            self.open_now(ws).await
        });
        lil_platform::timing::waited("workspace open", opened)
            .await
            .cloned()
    }

    /// The core's reporting route at `workspace:<ws's id>`.
    fn placed(&self, ws: &WorkspaceRef) -> PlacedSink {
        self.events
            .diagnostics_sink()
            .at(PlaceComponent::Workspace, &ws.id)
    }

    /// Boxed: its body is large, and [`WorkspaceHub::open`], which awaits it, is awaited from
    /// many places. A plain `fn` compiles it once instead of again in each codegen unit that
    /// reaches it.
    fn open_now<'a>(
        &'a self,
        ws: &'a WorkspaceRef,
    ) -> BoxFuture<'a, Result<Arc<OpenWorkspace>, ErrorBody>> {
        Box::pin(self.open_now_unboxed(ws))
    }

    async fn open_now_unboxed(&self, ws: &WorkspaceRef) -> Result<Arc<OpenWorkspace>, ErrorBody> {
        // 1.
        check_workspace(&ws.path);
        // 2. Both locks (D4) before anything else: the access follows from holding both.
        let root = ws.path.clone();
        let probe = self.probe.clone();
        let diagnostics = self.placed(ws);
        let taken =
            tokio::task::spawn_blocking(move || take_core_locks(&root, probe.as_ref(), &diagnostics))
            .await
            .unwrap_or_else(|e| {
                Err(LockError {
                    file: Path::new(WORKSPACE_DIR).join(CORE_LOCK),
                    error: std::io::Error::other(format!("the open stopped: {e}")),
                })
            })
            .map_err(|LockError { file, error: e }| {
                tracing::error!(answered = true, workspace = %ws.path.display(), file = %file.display(), error = %e, "core.lock can't be opened");
                ErrorBody::new(
                    &STORE_IO,
                    format!(
                        "The workspace can't be opened: its lock file can't be opened ({e}): {}\n\
                         The workspace: {}",
                        file.display(),
                        ws.path.display()
                    ),
                    "",
                )
            })?;
        let access = if taken.is_some() {
            Access::ReadWrite
        } else {
            Access::ReadOnly
        };
        if let Some(gate) = test_open_gate(&self.env) {
            test_gate_mark(&gate, ".reached");
            while !gate.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
        // 3.
        let state = self
            .states
            .for_workspace(ws, access)
            .await
            .map_err(|e| state_unavailable(ws, &e))?;
        // 3a.
        let keys = lock(&self.keys_hook).clone();
        if access == Access::ReadWrite
            && let Some(keys) = keys
        {
            keys(ws.id.clone(), state.clone()).await;
        }
        let _ = self.failpoints.hit("workspace.pending_keys_released");
        // 4.
        let undone = lock(&self.undone_put_backs_hook).clone();
        let (undone, known_since) =
            undone.map_or_else(|| (Some(Vec::new()), None), |hook| hook(ws));
        let store = Arc::new(
            Store::new(
                ws.path.clone(),
                state.clone(),
                self.failpoints.clone(),
                self.clock.clone(),
                self.ids.clone(),
                self.probe.clone(),
            )
            .with_access(access)
            .with_machine(&self.env.machine_id())
            .with_undone_put_backs(undone)
            .with_undone_known_since(known_since)
            .with_diagnostics(self.placed(ws)),
        );
        let mut conflicts = None;
        let mut put_back = Vec::new();
        if access == Access::ReadWrite {
            match store.recover().await {
                Ok(recovered) => {
                    tracing::info!(workspace = %ws.path.display(), report = ?recovered, "workspace recovered");
                    store
                        .diagnostics()
                        .passed(&CORE_UPKEEP_FAILED, Op::of("workspace.recover"));
                    conflicts = Some((recovered.conflict_copies, recovered.unlisted));
                    put_back = recovered.put_back;
                }
                Err(e) => {
                    tracing::warn!(workspace = %ws.path.display(), error = %e, "the workspace recovery stopped; it runs again at the next open");
                    let diagnostics = store.diagnostics();
                    diagnostics.report(
                        &CORE_UPKEEP_FAILED,
                        Op::of("workspace.recover"),
                        &format!(
                            "The workspace's recovery stopped; it runs again at the next open: {e}"
                        ),
                        Value::Null,
                    );
                }
            }
        }
        // 4a.
        self.record_id(ws, &store, access).await;
        // 5. The conflict copies come from recovery's walk (plan-2b Minor 9); only without one
        // (read-only, or a recovery that stopped) does the orphan scan walk the tree itself.
        let orphans = match conflicts {
            Some((conflicts, unlisted)) => {
                let walk = store.orphans_with_conflicts(conflicts).await;
                walk.map(|mut walk| {
                    walk.skipped.extend(unlisted);
                    walk
                })
            }
            None => store.orphan_walk().await,
        };
        let orphans = match orphans {
            Ok(OrphanWalk { orphans, skipped }) => {
                store
                    .diagnostics()
                    .passed(&CORE_UPKEEP_FAILED, Op::of("workspace.list_orphans"));
                // Everything was looked at (never so in a read-only open), and nothing is left to
                // review. What recovery put back just now is claimed below.
                if orphans.is_empty() && skipped.is_empty() && put_back.is_empty() {
                    store
                        .diagnostics()
                        .passed(&STORE_ORPHAN, Op::of("workspace.list_orphans"));
                }
                orphans
            }
            Err(e) => {
                tracing::warn!(workspace = %ws.path.display(), error = %e, "the orphans can't be listed");
                let diagnostics = store.diagnostics();
                diagnostics.report(
                    &CORE_UPKEEP_FAILED,
                    Op::of("workspace.list_orphans"),
                    &format!("The workspace's orphans can't be listed at this open: {e}"),
                    Value::Null,
                );
                Vec::new()
            }
        };
        // What recovery put back is a fix run you can undo (PDF-R19), recorded before the
        // orphans that stay are reported: the run claims the `store.orphan` finding, and the
        // report brings it back.
        if !put_back.is_empty() {
            let hook = lock(&self.put_back_hook).clone();
            match hook {
                Some(hook) => hook(ws, put_back),
                None => {
                    tracing::info!(workspace = %ws.path.display(), ?put_back, "orphans were put back at open; no fix run records them");
                }
            }
        }
        if !orphans.is_empty() {
            let paths: Vec<Value> = orphans.iter().map(|p| Value::from(p.as_str())).collect();
            // Recovery's orphans that weren't put back are listed in the workspace's
            // `store.orphan` finding (CORE-038; Appendix M "Orphans").
            if access == Access::ReadWrite {
                store.diagnostics().report(
                    &STORE_ORPHAN,
                    Op::of("workspace.list_orphans"),
                    &format!(
                        "{} {} listed for review",
                        lil_protocol::words::counted(paths.len(), "orphan", "orphans"),
                        lil_protocol::words::is_are(paths.len())
                    ),
                    json!({ "orphans": paths }),
                );
            }
            self.events
                .publish("workspace", json!({"kind": "orphans", "paths": paths}));
        }
        // 5a.
        let (root, probe) = (ws.path.clone(), self.probe.clone());
        let warnings = tokio::task::spawn_blocking(move || volume_warnings(probe.as_ref(), &root))
            .await
            .unwrap_or_default();
        if !warnings.is_empty() {
            tracing::info!(workspace = %ws.path.display(), ?warnings, "the workspace's volume can't be fully trusted");
            self.events.publish(
                "workspace",
                json!({
                    "kind": "volume_warning",
                    "id": ws.id,
                    "path": ws.path.display().to_string(),
                    "warnings": warnings,
                }),
            );
        }
        // 6.
        let index = self.open_index(ws, access).await;
        store.set_sink(index.clone());
        // 6a. Old trust records' sources by file name, once per workspace.
        if access == Access::ReadWrite {
            self.name_trust_refs(ws, &state, &store, &index).await;
            // A manifest that comes in later is named when a reconcile indexes it. The index may
            // wait for this, so it never waits on a version lock: a busy manifest is named in
            // the background.
            let weak = Arc::downgrade(&store);
            index.set_manifest_hook(Arc::new(move |manifests| {
                let weak = weak.clone();
                Box::pin(async move {
                    let Some(store) = weak.upgrade() else {
                        return;
                    };
                    let done = store.name_trust_refs(&manifests, false).await;
                    if !done.busy.is_empty() {
                        tokio::spawn(async move {
                            store.name_trust_refs(&done.busy, true).await;
                        });
                    }
                })
            }));
        }
        // 7.
        let watch = (access == Access::ReadWrite).then(|| self.start_watcher(ws, &store, &index));
        // 8.
        index.start_first();
        tracing::info!(
            workspace = %ws.path.display(),
            ?access,
            orphans = orphans.len(),
            "workspace open"
        );
        let open = Arc::new(OpenWorkspace {
            ws: ws.clone(),
            access,
            state,
            store,
            index,
            local_dir: self.env.workspace_local_dir_for(&ws.path, &ws.id).ok(),
            watch,
            orphans,
            lock: Mutex::new(taken),
            states: self.states.clone(),
            shut: Arc::new(AtomicBool::new(false)),
            gone: watch::Sender::new(()),
        });
        if access == Access::ReadWrite {
            spawn_daily_maintenance(&open, self.purged_assets_hook.clone());
        }
        spawn_verify_ticks(&open);
        let opened = lock(&self.opened_hook).clone();
        if let Some(hook) = opened {
            hook(&open);
        }
        Ok(open)
    }

    /// Step 6a: names the sources of old trust records (`Store::name_trust_refs`), once per
    /// workspace. It does nothing once the `done_once` row [`TRUST_REF_NAMES`] is there, and
    /// waits for a later open while the index has never been built (a new, rebuilt or
    /// in-memory index knows no manifest yet). The row is written after a pass that skipped
    /// no manifest. Nothing here fails the open: a problem is logged and the next open tries
    /// again.
    async fn name_trust_refs(
        &self,
        ws: &WorkspaceRef,
        state: &StateDb,
        store: &Store,
        index: &Index,
    ) {
        match state.done_once(TRUST_REF_NAMES).await {
            // The step is done for good: settled (QA-114).
            Ok(true) => {
                store
                    .diagnostics()
                    .settled(&CORE_UPKEEP_FAILED, Op::of("workspace.name_trust_refs"));
                return;
            }
            Ok(false) => {}
            Err(e) => {
                tracing::warn!(workspace = %ws.path.display(), error = %e, "the trust-record step can't read its marker; the next open tries again");
                let diagnostics = store.diagnostics();
                diagnostics.report(
                    &CORE_UPKEEP_FAILED, Op::of("workspace.name_trust_refs"),
                    &format!("The step that names the sources of old trust records can't read whether it ran; the next open tries again: {e}"),
                    Value::Null,
                );
                return;
            }
        }
        if index.needs_rebuild() {
            tracing::info!(workspace = %ws.path.display(), "the trust-record step waits for a built index: a later open runs it");
            return;
        }
        let manifests = match index.manifests().await {
            Ok(manifests) => manifests,
            Err(e) => {
                tracing::warn!(workspace = %ws.path.display(), error = %e, "the trust-record step can't list the manifests; the next open tries again");
                let diagnostics = store.diagnostics();
                diagnostics.report(
                    &CORE_UPKEEP_FAILED, Op::of("workspace.name_trust_refs"),
                    &format!("The step that names the sources of old trust records can't list the manifests; the next open tries again: {e}"),
                    Value::Null,
                );
                return;
            }
        };
        let done = store.name_trust_refs(&manifests, true).await;
        tracing::info!(
            workspace = %ws.path.display(),
            named = done.named.len(),
            skipped = done.skipped.len(),
            "the trust-record step ran"
        );
        if !done.skipped.is_empty() {
            return;
        }
        let now = self
            .clock
            .utc_now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        if let Err(e) = state.set_done_once(TRUST_REF_NAMES, now).await {
            tracing::warn!(workspace = %ws.path.display(), error = %e, "the trust-record step's marker can't be written; the next open runs it again");
            let diagnostics = store.diagnostics();
            diagnostics.report(
                &CORE_UPKEEP_FAILED, Op::of("workspace.name_trust_refs"),
                &format!("The step that names the sources of old trust records can't record that it ran; the next open runs it again: {e}"),
                Value::Null,
            );
        } else {
            // The step never runs in this workspace again: its one success settles it.
            store
                .diagnostics()
                .settled(&CORE_UPKEEP_FAILED, Op::of("workspace.name_trust_refs"));
        }
    }

    /// The workspace's watcher (step 7): `ReadDirectoryChangesW`, or the no-watcher mode when
    /// the folder can't be watched (or the fail point `watch.start` says so).
    fn start_watcher(
        &self,
        ws: &WorkspaceRef,
        store: &Arc<Store>,
        index: &Arc<Index>,
    ) -> Arc<Watcher> {
        let started = self.failpoints.hit("watch.start").and_then(|()| {
            Watcher::start(
                store.clone(),
                index.clone(),
                self.events.clone(),
                ws.id.clone(),
                self.watch.clone(),
            )
        });
        match started {
            Ok(watcher) => {
                store
                    .diagnostics()
                    .passed(&lil_protocol::codes::WATCH_LOST, Op::of("watch.serve"));
                watcher
            }
            Err(e) => {
                // The no-watcher mode reports `watch.lost` with this reason (`Shared::lost`).
                tracing::info!(workspace = %ws.path.display(), error = %e, "the workspace folder can't be watched");
                Watcher::unwatched(
                    store.clone(),
                    index.clone(),
                    self.events.clone(),
                    ws.id.clone(),
                    self.watch.clone(),
                    &format!(
                        "the workspace folder can't be watched ({e}); outside edits are found by `lil notify` and when the workspace opens"
                    ),
                )
            }
        }
    }

    /// Step 4a of [`WorkspaceHub::open`]: the workspace id (QA-038, rulings R1 and R3). A
    /// failure is logged and never fails the open: the id stays what it was read as.
    async fn record_id(&self, ws: &WorkspaceRef, store: &Store, access: Access) {
        use lil_platform::names::WORKSPACE_FILE;
        // Only `lilith.yaml`: a legacy workspace file is never written, nor read for an id.
        let file = ws.path.join(WORKSPACE_FILE);
        match std::fs::read_to_string(&file) {
            Ok(text) => match workspace_id_key(&text) {
                Ok(WorkspaceIdKey::Valid(_)) => {
                    let diagnostics = store.diagnostics();
                    diagnostics
                        .file(WORKSPACE_FILE)
                        .passed(&STORE_FILE_UNUSABLE, Op::of("workspace.read_id"));
                    // The id is written: the write has nothing to do, a good run of it.
                    diagnostics.passed(&CORE_UPKEEP_FAILED, Op::of("workspace.write_id"));
                }
                Ok(WorkspaceIdKey::Malformed(value)) => {
                    tracing::warn!(file = %file.display(), %value, id = %ws.id, "the workspace's `id` isn't a workspace id (16 lowercase hex characters); its path's hash stands in, and the file is left as it is");
                    let diagnostics = store.diagnostics().file(WORKSPACE_FILE);
                    diagnostics.report(
                        &STORE_FILE_UNUSABLE, Op::of("workspace.read_id"),
                        &format!("The `id` in {WORKSPACE_FILE} isn't a workspace id (16 lowercase hex characters), so the id made from the folder's path stands in; the file is left as it is."),
                        json!({"file": WORKSPACE_FILE, "value": value}),
                    );
                }
                Ok(WorkspaceIdKey::Absent) if access == Access::ReadWrite => {
                    store
                        .diagnostics()
                        .file(WORKSPACE_FILE)
                        .passed(&STORE_FILE_UNUSABLE, Op::of("workspace.read_id"));
                    let edit = YamlEdit::SetScalar {
                        path: vec!["id".to_string()],
                        value: ws.id.clone(),
                    };
                    let rel = WsPath::parse(WORKSPACE_FILE).expect("a valid relative path");
                    match store.edit_yaml(&rel, &[edit], Writer::Other).await {
                        Ok(_) => {
                            tracing::info!(file = %file.display(), id = %ws.id, "the workspace id was written");
                            store
                                .diagnostics()
                                .passed(&CORE_UPKEEP_FAILED, Op::of("workspace.write_id"));
                        }
                        Err(e) => {
                            tracing::warn!(file = %file.display(), error = %e, "the workspace id can't be written; it is written at the next open");
                            let diagnostics = store.diagnostics();
                            diagnostics.report(
                                &CORE_UPKEEP_FAILED, Op::of("workspace.write_id"),
                                &format!("The workspace id can't be written to {WORKSPACE_FILE}; it is written at the next open: {e}"),
                                json!({"file": WORKSPACE_FILE}),
                            );
                        }
                    }
                }
                Ok(WorkspaceIdKey::Absent) => store
                    .diagnostics()
                    .file(WORKSPACE_FILE)
                    .passed(&STORE_FILE_UNUSABLE, Op::of("workspace.read_id")),
                Err(e) => {
                    tracing::warn!(file = %file.display(), error = %e, "the workspace file can't be read for its id");
                    let diagnostics = store.diagnostics().file(WORKSPACE_FILE);
                    diagnostics.report(
                        &STORE_FILE_UNUSABLE,
                        Op::of("workspace.read_id"),
                        &format!("{WORKSPACE_FILE} can't be read for the workspace id: {e}"),
                        json!({"file": WORKSPACE_FILE}),
                    );
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                store
                    .diagnostics()
                    .file(WORKSPACE_FILE)
                    .passed(&STORE_FILE_UNUSABLE, Op::of("workspace.read_id"));
            }
            Err(e) => {
                tracing::warn!(file = %file.display(), error = %e, "the workspace file can't be read for its id");
                let diagnostics = store.diagnostics().file(WORKSPACE_FILE);
                diagnostics.report(
                    &STORE_FILE_UNUSABLE,
                    Op::of("workspace.read_id"),
                    &format!("{WORKSPACE_FILE} can't be read for the workspace id: {e}"),
                    json!({"file": WORKSPACE_FILE}),
                );
            }
        }
        if let Err(e) = record_workspace_id(&self.env, &ws.path, &ws.id, &self.failpoints).await {
            tracing::warn!(workspace = %ws.path.display(), error = %e, "the workspace id can't be recorded in suite.toml");
            let diagnostics = store.diagnostics();
            diagnostics.report(
                &CORE_UPKEEP_FAILED, Op::of("workspace.record_id"),
                &format!("The workspace id can't be recorded in suite.toml; the next open tries again: {e}"),
                Value::Null,
            );
        } else {
            store
                .diagnostics()
                .passed(&CORE_UPKEEP_FAILED, Op::of("workspace.record_id"));
        }
    }

    /// The workspace's index (step 6): read-write, `index.db` in the workspace's local folder,
    /// removed and rebuilt when damaged (ARCH-089); read-only, an in-memory index that never
    /// touches `index.db`, which on a non-system volume both channels share (ARCH-097). When
    /// `index.db` can't be opened at all, an in-memory index stands in (it is disposable).
    async fn open_index(&self, ws: &WorkspaceRef, access: Access) -> Arc<Index> {
        let (root, probe) = (ws.path.clone(), self.probe.clone());
        let file = match access {
            Access::ReadWrite => self
                .env
                .workspace_local_dir_for(&ws.path, &ws.id)
                .map(|dir| dir.join("index.db"))
                .map_err(|e| IndexError::Io(e.to_string())),
            Access::ReadOnly => Err(IndexError::Io("read-only".to_string())),
        };
        let opened = match file {
            Ok(file) => {
                let (root, probe) = (root.clone(), probe.clone());
                tokio::task::spawn_blocking(move || Index::open(&file, &root, probe))
                    .await
                    .unwrap_or_else(|e| Err(IndexError::Io(format!("the open stopped: {e}"))))
                    .inspect_err(|e| {
                        tracing::warn!(workspace = %ws.path.display(), error = %e, "index.db can't be opened; an in-memory index stands in");
                        let diagnostics = self.placed(ws);
                        diagnostics.report(
                            &INDEX_UNAVAILABLE, Op::of("index.open"),
                            &format!("index.db can't be opened, so an index kept in memory stands in until the workspace opens again: {e}"),
                            Value::Null,
                        );
                    })
                    .ok()
            }
            Err(_) => None,
        };
        let index = match opened {
            Some(index) => index,
            None => Index::open_in_memory(&root, probe).unwrap_or_else(|e| {
                // SQLite can't make an in-memory database only when the process is out of
                // memory; nothing sensible remains.
                panic!("an in-memory index can't be created: {e}")
            }),
        };
        Arc::new(index.with_diagnostics(self.placed(ws)))
    }

    /// Lets go of the workspace `id` if it is open. Unless a call still holds it, it is closed
    /// now: its `state.db` is closed (its queued jobs run first), then `core.lock` is released.
    /// Otherwise the last call that holds it closes it as it ends, and until then a new
    /// [`WorkspaceHub::open`] takes it back as it is (its running idempotency rows stay this
    /// core's). A later open opens it anew, once the close has finished.
    ///
    /// The workspace is entered in the closing list (and its "gone" signal subscribed to)
    /// under the same lock that takes it out of the open cells, before this hub's reference is
    /// dropped. So an open racing the close always sees it: while it lives, the open takes it
    /// back; once its drop has begun, the open waits for that drop to release `core.lock` and
    /// close its `state.db` (both keyed by the workspace id) before it opens anew. A workspace
    /// whose first open is still running is left as it is.
    pub async fn close(&self, id: &str) {
        let open = {
            let mut opens = lock(&self.opens);
            let Some(open) = opens.cells.get(id).and_then(|c| c.get().cloned()) else {
                return;
            };
            opens.cells.remove(id);
            opens.closing.retain(|_, c| c.open.strong_count() > 0);
            opens.closing.insert(
                id.to_string(),
                Closing {
                    open: Arc::downgrade(&open),
                    gone: open.gone.subscribe(),
                },
            );
            open
        };
        if Arc::strong_count(&open) > 1 {
            tracing::info!(workspace = %open.ws.path.display(), "workspace let go of; it closes when its last call ends");
        }
        // The last reference closes it as it drops: on a blocking thread when that is this one.
        let ended = tokio::task::spawn_blocking(move || drop(open)).await;
        self.close_ended(id, ended);
    }

    /// [`WorkspaceHub::close`] for every open workspace but `id` and the default, read at each
    /// close: another switch meanwhile may have made it one of them.
    pub async fn close_others(&self, id: &str) {
        let open: Vec<String> = lock(&self.opens).cells.keys().cloned().collect();
        for other in open.iter().filter(|o| *o != id) {
            if self.default_id().as_ref() != Some(other) {
                self.close(other).await;
            }
        }
    }

    /// The close of the workspace `id` ended: a fault is a `core.bug`, else a good run of it.
    fn close_ended(&self, id: &str, ended: Result<(), tokio::task::JoinError>) {
        let sink = self.events.diagnostics_sink();
        let op = Op::new("workspace.close", id);
        match ended {
            Ok(()) => sink.passed(&CORE_BUG, PlaceComponent::Process, CORE_PROCESS, op),
            Err(e) => {
                tracing::error!(error = %e, "closing a workspace failed");
                sink.report(
                    &CORE_BUG,
                    PlaceComponent::Process,
                    CORE_PROCESS,
                    op,
                    &format!("Closing a workspace failed: {e}"),
                    panics::joined(&e, Value::Null),
                );
            }
        }
    }

    /// Closes every open workspace now, also those still in use, and opens none after. The
    /// core runs it at shutdown, after its calls have drained and before its state databases
    /// close.
    pub async fn close_all(&self) {
        let opens: Vec<Arc<OpenWorkspace>> = {
            let mut opens = lock(&self.opens);
            opens.closed = true;
            let cells: Vec<_> = opens.cells.drain().map(|(_, cell)| cell).collect();
            let closing: Vec<_> = opens.closing.drain().map(|(_, c)| c.open).collect();
            cells
                .into_iter()
                .filter_map(|c| c.get().cloned())
                .chain(closing.into_iter().filter_map(|w| w.upgrade()))
                .collect()
        };
        for open in opens {
            let id = open.ws.id.clone();
            let ended = tokio::task::spawn_blocking(move || open.close_now()).await;
            self.close_ended(&id, ended);
        }
    }
}

/// How often a read-write workspace runs [`Store::maintenance`] while it is open; the first
/// pass starts right after the open (ARCH-058, CORE-032, CORE-037).
pub const MAINTENANCE_PERIOD: Duration = Duration::from_secs(24 * 60 * 60);

/// Runs [`Store::maintenance`] on `open`'s store in the background: a first pass at once, then
/// every [`MAINTENANCE_PERIOD`] (on tokio's clock), so an open never waits for it.
///
/// The task holds no reference to the [`OpenWorkspace`], only a weak one to its store and the
/// workspace's `shut` flag, so a close (or a reopen, which waits for the close) is never held
/// up by a pass. A pass stops between trash entries and between assets once the workspace is
/// closed, and a closed workspace ends the task. The deleted assets the pass purged go next to
/// the hook the server sets ([`PurgedAssetsHook`], CORE-176: the pick log's clean-up), read from
/// `hook` at that moment, with the store and the local data folder; without a hook, or without
/// a local data folder, nothing more happens.
fn spawn_daily_maintenance(open: &Arc<OpenWorkspace>, hook: Arc<Mutex<Option<PurgedAssetsHook>>>) {
    let (store, shut, path, local) = (
        Arc::downgrade(&open.store),
        open.shut.clone(),
        open.ws.path.clone(),
        open.local_dir.clone(),
    );
    tokio::spawn(async move {
        let mut ticks = tokio::time::interval(MAINTENANCE_PERIOD);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            // The first tick fires at once.
            ticks.tick().await;
            if shut.load(Ordering::SeqCst) {
                break;
            }
            let Some(store) = store.upgrade() else {
                break;
            };
            let stop = || shut.load(Ordering::SeqCst);
            // An entry or asset the pass couldn't handle is reported and skipped by its own step,
            // which passes its own operation when it succeeds; this passes the pass as a whole.
            match store.maintenance_until(store.now_utc(), &stop).await {
                Ok(report) => {
                    store
                        .diagnostics()
                        .passed(&CORE_UPKEEP_FAILED, Op::of("workspace.maintain"));
                    if !report.purged.is_empty() || !report.runs_trashed.is_empty() {
                        tracing::info!(workspace = %path.display(), purged = report.purged.len(), purged_assets = report.purged_assets.len(), runs_trashed = report.runs_trashed.len(), "workspace maintenance");
                    }
                    if let Some(local) = local.clone()
                        && !report.purged_assets.is_empty()
                    {
                        let hook = lock(&hook).clone();
                        if let Some(hook) = hook {
                            hook(store.clone(), local, report.purged_assets).await;
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!(workspace = %path.display(), error = %e, "the workspace maintenance stopped; it runs again later");
                    let diagnostics = store.diagnostics();
                    diagnostics.report(
                        &CORE_UPKEEP_FAILED, Op::of("workspace.maintain"),
                        &format!("The workspace's daily upkeep (the trash, rejected runs) stopped; it runs again later: {e}"),
                        Value::Null,
                    );
                }
            }
        }
    });
}

/// How often the index hashes files whose hash it took on trust (a cold rebuild's manifest
/// hashes), and how many at most per tick (CORE-041).
pub const VERIFY_PERIOD: Duration = Duration::from_secs(1);
pub const VERIFY_BATCH: usize = 200;

/// Runs [`Index::verify_pending`] on `open`'s index every [`VERIFY_PERIOD`] (on tokio's clock)
/// while the workspace stays open. Its mismatches go to the watcher, which decides what they
/// are (the index never calls one a human edit, CORE-010); a read-only workspace only logs
/// them. The task holds only weak references to the index and the watcher and the `shut` flag,
/// so it never keeps a closed workspace alive.
fn spawn_verify_ticks(open: &Arc<OpenWorkspace>) {
    spawn_index_ticks(
        &open.index,
        open.watch.as_ref(),
        open.shut.clone(),
        open.ws.path.clone(),
        open.store.diagnostics().clone(),
    );
}

/// `spawn_verify_ticks`' task on `index`, with the watcher `watch` when there is one, until
/// `shut` is set or the index is dropped; `path` names the workspace in the log, and a failed
/// run is reported to `diagnostics`. Public so a test drives the tick on an index of its own.
pub fn spawn_index_ticks(
    index: &Arc<Index>,
    watch: Option<&Arc<Watcher>>,
    shut: Arc<AtomicBool>,
    path: PathBuf,
    diagnostics: PlacedSink,
) {
    let index = Arc::downgrade(index);
    let watch = watch.map(Arc::downgrade);
    tokio::spawn(async move {
        let mut ticks = tokio::time::interval(VERIFY_PERIOD);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // Each runs every tick: only the first failure after a success is reported.
        let (parked_latch, verify_latch) = (FailureLatch::default(), FailureLatch::default());
        loop {
            ticks.tick().await;
            if shut.load(Ordering::SeqCst) {
                break;
            }
            let Some(index) = index.upgrade() else {
                break;
            };
            index.ready().await;
            if index.failed() {
                // The first whole-workspace run failed: try it again (the read tools answer
                // store.io until one succeeds).
                match index.retry_first().await {
                    Ok(_) => index.passed(Op::of("index.reconcile")),
                    Err(e) => {
                        tracing::debug!(workspace = %path.display(), error = %e, "the workspace still can't be indexed");
                    }
                }
                continue;
            }
            // Parked paths (a read a store write's re-read or a rescan couldn't take) are
            // re-checked when due, 1, 2, 4, 8 and 16 s apart, so a hold that ends is caught
            // without another file event or a watcher (audit M-1); through the watcher when
            // there is one, which decides what the re-check found, as after a batch. Nothing
            // runs while no parked path is due.
            // Both report `core.upkeep_failed` here, each with its own operation, so the
            // verification's successes never verify a re-check's finding (QA-114).
            let now = index.now();
            if index.parked_due(now) {
                match watch.as_ref().and_then(std::sync::Weak::upgrade) {
                    Some(watch) => watch.retry_parked_due(now).await,
                    None => match index.retry_parked_due(now).await {
                        Ok(_) => {
                            parked_latch.succeeded();
                            diagnostics
                                .passed(&CORE_UPKEEP_FAILED, Op::of(crate::watch::RETRY_PARKED));
                        }
                        Err(e) if parked_latch.failed() => {
                            tracing::warn!(workspace = %path.display(), error = %e, "parked paths couldn't be re-checked");
                            diagnostics.report(
                                &CORE_UPKEEP_FAILED, Op::of(crate::watch::RETRY_PARKED),
                                &format!("Files the index set aside for a later look couldn't be looked at again; it tries again later: {e}"),
                                Value::Null,
                            );
                        }
                        Err(e) => {
                            tracing::debug!(workspace = %path.display(), error = %e, "parked paths still can't be re-checked");
                        }
                    },
                }
            }
            match index.verify_pending(VERIFY_BATCH).await {
                Ok(mismatches) => {
                    verify_latch.succeeded();
                    diagnostics.passed(&CORE_UPKEEP_FAILED, Op::of("index.tick.verify"));
                    for m in &mismatches {
                        tracing::info!(workspace = %path.display(), path = %m.path, sha256 = %m.sha256, recorded = %m.recorded, "a file differs from the hash its manifest records");
                    }
                    drop(index);
                    if let Some(watch) = watch.as_ref().and_then(std::sync::Weak::upgrade) {
                        watch.mismatches(mismatches).await;
                    }
                }
                Err(IndexError::ActorGone) => break,
                Err(e) if verify_latch.failed() => {
                    tracing::warn!(workspace = %path.display(), error = %e, "the index verification stopped; it runs again later");
                    diagnostics.report(
                        &CORE_UPKEEP_FAILED, Op::of("index.tick.verify"),
                        &format!("The check of the files' hashes against their manifests stopped; it runs again later: {e}"),
                        Value::Null,
                    );
                }
                Err(e) => {
                    tracing::debug!(workspace = %path.display(), error = %e, "the index verification still fails");
                }
            }
        }
    });
}

/// The default workspace of `env`'s `suite.toml`, resolved; `None` for no file, a file that
/// doesn't parse, no default, or a default whose folder is gone.
pub(crate) fn default_of(env: &Env) -> Option<WorkspaceRef> {
    let text = env.read_suite_toml().ok()?;
    let suite = SuiteToml::parse(&text).ok()?;
    let default = suite.default_workspace.filter(|p| !p.is_empty())?;
    let (id, path) = id_of(Path::new(&default))?;
    Some(WorkspaceRef { id, path })
}

/// The registered workspace (default or not) whose folder has the id `id`, resolved; `None`
/// for no file, a file that doesn't parse, or no such folder.
pub(crate) fn registered_ref(env: &Env, id: &str) -> Option<WorkspaceRef> {
    let text = env.read_suite_toml().ok()?;
    let suite = SuiteToml::parse(&text).ok()?;
    suite
        .default_workspace
        .iter()
        .chain(suite.workspaces.iter().map(|w| &w.path))
        .filter(|p| !p.is_empty())
        .filter_map(|p| id_of(Path::new(p)))
        .find(|(found, _)| found == id)
        .map(|(id, path)| WorkspaceRef { id, path })
}

/// `state.unavailable` for a workspace `state.db` that can't be opened. A damaged, newer or
/// mid-write file needs the person: a retry can't help, and `lil doctor` offers the repair.
fn state_unavailable(ws: &WorkspaceRef, e: &StateError) -> ErrorBody {
    tracing::error!(answered = true, workspace = %ws.path.display(), error = %e, "the workspace state.db can't be opened");
    let next = match e {
        StateError::TooNew { .. } | StateError::Corrupt(_) | StateError::HotJournal => {
            "this needs you: run `lil doctor` in a terminal; it explains what it found and asks \
             before it sets the database aside"
        }
        _ => "retry with the same idempotency key",
    };
    ErrorBody::new(
        &STATE_UNAVAILABLE,
        format!(
            "The state database of the workspace is not available ({e}); {next}. The \
             workspace: {}",
            ws.path.display()
        ),
        "",
    )
}

/// The gate file of [`ENV_TEST_OPEN_GATE`], on a test channel where it is set; else `None`.
fn test_open_gate(env: &Env) -> Option<PathBuf> {
    if !matches!(env.channel(), lil_platform::Channel::Test(_)) {
        return None;
    }
    std::env::var_os(ENV_TEST_OPEN_GATE)
        .filter(|g| !g.is_empty())
        .map(PathBuf::from)
}

/// `gate` with `suffix` added to its name.
fn beside(gate: &Path, suffix: &str) -> PathBuf {
    let mut path = gate.as_os_str().to_owned();
    path.push(suffix);
    PathBuf::from(path)
}

/// Makes the empty file `gate` + `suffix`, once ([`ENV_TEST_OPEN_GATE`]).
fn test_gate_mark(gate: &Path, suffix: &str) {
    let _ = fsops::write_new_file(
        &beside(gate, suffix),
        "open-gate.tmp",
        b"",
        &FailPoints::none(),
    );
}

#[cfg(test)]
mod tests {
    use lil_protocol::{ErrorCategory, RetryPolicy};
    use lil_testkit::TestEnv;

    use super::*;

    fn id(path: &Path) -> String {
        Env::workspace_hash(&std::fs::canonicalize(path).expect("canonicalize"))
    }

    #[test] // spec: ARCH-030
    fn none_means_no_workspace() {
        let env = TestEnv::new();
        // No suite.toml at all.
        assert_eq!(resolve_workspace(&env.env, "none", "t"), Ok(None));
        let ws = env.make_workspace("alpha");
        env.register_workspace(&ws, true);
        assert_eq!(resolve_workspace(&env.env, "none", "t"), Ok(None));
    }

    #[test] // spec: ARCH-030, ARCH-090
    fn default_workspace_id_resolves() {
        let env = TestEnv::with_label("Ünïcödé space");
        let other = env.make_workspace("other");
        let ws = env.make_workspace("Ünïcödé space");
        env.register_workspace(&other, false);
        env.register_workspace(&ws, true);
        let found = resolve_workspace(&env.env, &id(&ws), "t")
            .expect("the default workspace resolves")
            .expect("a workspace");
        assert_eq!(found.id, id(&ws));
        assert_eq!(found.id.len(), 16);
        assert!(
            !found.path.to_string_lossy().starts_with(r"\\?\"),
            "{}",
            found.path.display()
        );
        assert_eq!(
            std::fs::canonicalize(&found.path).unwrap(),
            std::fs::canonicalize(&ws).unwrap()
        );
    }

    #[test] // spec: ARCH-030
    fn unregistered_id_is_unknown() {
        let env = TestEnv::new();
        let ws = env.make_workspace("alpha");
        let check = |requested: &str| {
            let err = resolve_workspace(&env.env, requested, "t_9").unwrap_err();
            assert_eq!(err.code, "workspace.unknown", "{requested}");
            assert_eq!(err.category, ErrorCategory::UserFixable);
            assert_eq!(err.retry, RetryPolicy::AfterResolve);
            assert_eq!(err.trace_id, "t_9");
        };
        // No suite.toml yet.
        check(&id(&ws));
        // Registered: a workspace that exists but is not listed, and ids that match nothing.
        let listed = env.make_workspace("listed");
        env.register_workspace(&listed, true);
        check(&id(&ws));
        check("0123456789abcdef");
        check("not-an-id");
        check("");
    }

    #[test] // spec: ARCH-090
    fn second_workspace_is_refused_naming_the_default() {
        let env = TestEnv::with_label("Ünïcödé space");
        let default = env.make_workspace("default");
        let second = env.make_workspace("second");
        env.register_workspace(&default, true);
        env.register_workspace(&second, false);
        let err = resolve_workspace(&env.env, &id(&second), "t").unwrap_err();
        assert_eq!(err.code, "workspace.unsupported");
        assert_eq!(err.category, ErrorCategory::UserFixable);
        let (default, second) = (default.display(), second.display());
        assert!(
            err.message.contains(&default.to_string()),
            "{}",
            err.message
        );
        assert!(err.message.contains("lil workspace use"), "{}", err.message);
        assert!(
            err.message
                .contains(&format!("`lil workspace use \"{second}\"`")),
            "{}",
            err.message
        );
        let fix = err.fix.expect("a fix");
        assert_eq!(fix.ui_action.id, "workspace.set_default");
        assert_eq!(
            fix.ui_action.label,
            format!("Use {second} as the default workspace")
        );
        let hint = fix.agent_hint.expect("an agent hint (QA-003)");
        assert_eq!(hint.tool, "workspace.set_default");
        assert_eq!(hint.arguments, json!({"path": second.to_string()}));
    }

    #[test] // spec: ARCH-090
    fn second_workspace_without_a_default_is_refused() {
        let env = TestEnv::new();
        let second = env.make_workspace("second");
        env.register_workspace(&second, false);
        let err = resolve_workspace(&env.env, &id(&second), "t").unwrap_err();
        assert_eq!(err.code, "workspace.unsupported");
        assert!(err.message.contains("lil workspace use"), "{}", err.message);
    }

    #[test] // spec: ARCH-030
    fn vanished_workspace_is_unknown() {
        let env = TestEnv::new();
        // Folders removed by dropping their `TempDir` (lil-core code itself never deletes).
        let default = tempfile::tempdir_in(env.root()).unwrap();
        let second = tempfile::tempdir_in(env.root()).unwrap();
        env.register_workspace(default.path(), true);
        env.register_workspace(second.path(), false);
        let (default_id, second_id) = (id(default.path()), id(second.path()));
        assert!(resolve_workspace(&env.env, &default_id, "t").is_ok());
        drop(default);
        drop(second);
        for gone in [default_id, second_id] {
            let err = resolve_workspace(&env.env, &gone, "t").unwrap_err();
            assert_eq!(err.code, "workspace.unknown");
        }
    }
}
