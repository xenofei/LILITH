//! The running core (infrastructure, not a CORE-014 module): it builds every module, serves
//! them through the [`crate::transport`] (the named-pipe listener, ARCH-024–026, ARCH-033, whose
//! items are re-exported here), and shuts down.
//!
//! - [`RunningCore`] shuts down once the [`Lifecycle`] drains (ARCH-021): the lifecycle's
//!   wait and steps, then the open workspaces close (their `state.db` first, then
//!   `core.lock`), then the state databases close, then the pipe.
//! - The jobs ([`crate::jobs`]) are the dispatcher's: before it serves, the core registers
//!   their handlers (the test channels' `test.job`), reads `[jobs] preempt_agent_batches`,
//!   stops them starting queued jobs once a drain begins, recovers the suite scope's jobs
//!   (ARCH-022; a job that never reached an engine is held instead, P4a-R41), checks the stall
//!   rule every 5 s (ARCH-072), and adds the `jobs` idle blocker (ARCH-020) and the
//!   `PersistInterrupted` shutdown step (ARCH-021). The default workspace's jobs are
//!   recovered once it opens. The GPU scheduler ([`crate::jobs::scheduler`]) is their
//!   admission, and every telemetry sample kicks them: a job waiting for VRAM is asked about
//!   again, and the watchdog looks at the running ones.
//! - The hardware telemetry ([`crate::telemetry`]) starts before the dispatcher is built: this
//!   machine's hardware sampled once a second, or on a test channel the fake hardware script
//!   (`LIL_TEST_FAKE_HW`) advanced only by `test.hw_tick`. Its tools and its topic's snapshot
//!   are registered, the default workspace's hardware profile is checked once the workspace is
//!   open and the first sample is in (CORE-067), and sampling stops right after the shutdown
//!   steps. Its history gives each job its estimate at submission (the jobs' estimator,
//!   CORE-161), and each verified app's process is tracked with role `app` while it is
//!   connected (`AppTracker`, P4a-R27).
//! - The confirmations ([`crate::confirm`]) are stage 5's confirm half ([`AgentConfirm`]), the
//!   router's `app/*` methods and an idle blocker (ARCH-020; never a drain's). The suite
//!   database's pending ones are loaded at start, the default workspace's once it opens, and
//!   expired ones are marked every second.
//! - The meter ([`crate::meter`]) is stage 8 ([`MeterSettle`]), the engines' usage sink, and the
//!   jobs' first completion; it registers `usage.summary` (and `test.meter_external` on test
//!   channels), and turns the usage rows a dead core left into `pending` lines: the suite's
//!   before the core serves, the default workspace's once it opens.
//! - The caps ([`crate::meter::Caps`]) are stage 5's cap half (through [`Confirm`]), the reserve
//!   stage, the settle after stage 8's usage lines, the jobs' second completion and their
//!   reservation hand-over, `caps.get` and the router's `app/caps.set`. A dead core's held
//!   reservations are repaired before the meter's recovery of the same scope: the suite's
//!   before the core serves, the default workspace's once it opens.
//! - The engines ([`crate::engines`]) are built once the dispatcher's jobs exist (their tools
//!   find them through a slot filled before the core serves). They register the node-install
//!   handler, are the GPU scheduler's engine processes and unload, have ComfyUI's models folder
//!   measured with the workspace, and stop an owned ComfyUI in the `StopEngines` shutdown step.
//!   Their outside-jobs watch is an idle blocker (it holds no drain), and their observation
//!   ([`Engines::observe`]: the outside-jobs poll every 2 s while ComfyUI is ready, the model
//!   inventory each time it becomes ready) starts with the suite's jobs recovered.
//! - The desktop ([`crate::desktop`], P4a-R24): `real_desktop` on the stable and dev channels,
//!   a `FakeDesktop` on test channels (which `test.desktop` sets). Its settings are read from
//!   `suite.toml` before the dispatcher is built (`desktop.get`, and the router's
//!   `app/desktop.set`); once the jobs exist, the fullscreen poll starts (every 2 s, or
//!   `LIL_TEST_DESKTOP_POLL_MS` on a test channel), with the auto-pause and keep-awake, and
//!   the session-end window's sleep broadcasts go to the poll's sleep log. Keep-awake releases
//!   its request when the shutdown ends. A test channel's fake desktop starts with the
//!   handlers `missing`, as before the notification setup, so its notification path can't
//!   reach you until a test sets it up (`test.desktop`).
//! - The notifier ([`crate::interchange::Notifier`], APP-146) starts with the fullscreen poll,
//!   before the dispatcher is built: it is the confirmations' notification path (ARCH-055)
//!   and posts `notify.claude_code`'s and an agent's `open_in`'s toasts, and it reads the
//!   jobs' batches once they exist. Each recovery that holds jobs (P4a-R41), at start or of a
//!   workspace first used later, posts one toast for them (the jobs' restart-hold sink). After
//!   each confirmation load (the suite's at start, the default workspace's once it opens) the
//!   notifier reconciles the confirmation toasts with the pending confirmations.
//! - The thumbnail cache ([`crate::interchange::thumbs::ThumbService`], APP-038; P4b-R32) is
//!   built with the hub, before the registry: it fills the asset services' `thumbs` slot and
//!   serves the router's `app/thumbs.request`. Its clean-up runs after the default workspace's
//!   first finished reconcile and every 24 h, until the drain. Each render waits
//!   `LIL_TEST_THUMB_SLOW_MS` first on a test channel. Its size cap is `suite.toml`'s
//!   `[thumbnails] cache_cap_mib` as read at start, and its Diagnostics tools are registered
//!   with Diagnostics' own.
//! - The diagnostics ([`crate::diagnostics`], P4a-R24) are built with the telemetry and the
//!   engines' slot before the dispatcher; they are its error sink (each error outcome is a
//!   recent error) and a router observer (the apps' build ids for the bundle).
//! - The ComfyUI inbox ([`crate::inbox`], CORE-179, P4b-R32) is built before the dispatcher,
//!   with `suite.toml`'s `[engines.comfyui] watch_output` as read at start and the asset
//!   services' `thumbs` slot; its tools are registered there. It learns the owned engine's
//!   output folder through [`EnginesOutput`] over the engines' slot, is kicked when the engine
//!   becomes ready or stops, and gives the thumbnail clean-up its entries' hashes. Its watch
//!   and its daily retention pass end at the drain.

use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use lil_platform::desktop::{Desktop, HandlerState, real_desktop};
use lil_platform::desktop_fake::FakeDesktop;
use lil_platform::session_end::{PowerEvent, SessionEnd, SessionEndSim, SessionEndWatcher};
use lil_platform::{Env, process};
use lil_protocol::CallerKind;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::config::{CoreConfig, CoreExit, ParentWatchFault, ParentWatchStep};
use crate::confirm::{AgentConfirm, Confirm, MCP_CONFIRMATION, NotificationPath, UiPresence};
use crate::desktop::{
    AutoPause, DesktopSettingsStore, DesktopWatch, KeepAwake, UiApps, start_autopause,
    start_keep_awake,
};
use crate::diagnostics::{Diagnostics, DiagnosticsSources, register_diagnostics_tools};
use crate::docs::{Holds, TestHolds, register_doc_tools, register_test_hold};
use crate::engines::tools::{EnginesSlot, register_engine_test_tools, register_engine_tools};
use crate::engines::{ComfyConfig, EngineClass, EngineState, Engines};
use crate::events::EventBus;
use crate::inbox::{EngineOutput, Inbox, InboxOptions, STABLE_WAIT, register_inbox_tools};
use crate::interchange::thumbs::{ThumbOptions, ThumbService, register_thumbs_tools};
use crate::interchange::{Interchange, Notifier, NotifierParts, register_interchange_tools};
use crate::jobs::Estimator;
use crate::jobs::scheduler::GpuScheduler;
use crate::lifecycle::{DrainReason, IDLE_TICK, Lifecycle, ShutdownReport};
use crate::meter::{Caps, Meter, MeterSettle, register_caps_tools, register_meter_tools};
use crate::projects::ActiveProjects;
use crate::resources::{Resources, register_resource_tools, spawn_personal_maintenance};
use crate::rpc::RpcRouter;
use crate::session::Session;
use crate::state::{OnFatal, StateError, StateRegistry};
use crate::store::Personal;
use crate::telemetry::{self, HwSources, PowerSettings, Telemetry, TickMode};
use crate::tools::backup_tools::{BackupParts, Backups, RestoreJob, RunJob, register_backup_tools};
use crate::tools::integrity_tools::{
    Integrity, IntegrityJob, IntegrityParts, register_integrity_tools,
};
use crate::tools::{
    AssetServices, Dispatcher, PipelineHooks, Registry, TestGates, TestJobHandler, ToolEstimates,
    core_registry, register_desktop_tools, register_hw_tick, register_telemetry_tools,
    register_test_desktop,
};
use crate::transport::serve_with;
pub use crate::transport::{
    ConnCtx, ConnObserver, Listener, MAX_IN_FLIGHT_PER_CONN, OUTBOUND_CAPACITY, Router,
    ServerStats, claim_pipe, serve,
};
use crate::workspace::WorkspaceHub;

/// `asset.trash`'s in-use check (CORE-157, P4b-R24, P4b-R32), over the call's workspace:
/// - a sign-off: the asset's version lock is held (tried without waiting, never waited on);
/// - a job: an unfinished (`queued` or `running`) job in the workspace's `state.db` whose row,
///   or whose stored arguments (`project`/`asset_id`, or `asset: {project, asset_id}`), name
///   the asset; a job's own project stands in for arguments that name none;
/// - a hold: a document hold whose path, as the hold keeps it, reaches the asset folder or
///   something under it: a relative path of a hold the workspace's sessions can see (its own and
///   loose ones), taken under the workspace, or an absolute path of any hold. It counts when its
///   plain form or its final form ([`final_form`]: trailing dots and spaces, 8.3 names and
///   junctions, review M-1) lies under the folder ([`hold_uses_folder`], re-review N-1), and
///   when the root or the path can't be resolved (fail closed).
///
/// Names compare without regard to case, as Windows paths do. A `state.db` that can't be read
/// is an error, so the trash is refused (fail closed).
struct ServerAssetUse {
    holds: Arc<Holds>,
}

/// Whether `job` names `project`/`asset_id` (see [`ServerAssetUse`]).
fn job_names_asset(job: &crate::jobs::record::JobRow, project: &str, asset_id: &str) -> bool {
    let same = |a: Option<&str>, b: &str| a.is_some_and(|a| a.eq_ignore_ascii_case(b));
    fn text(v: Option<&serde_json::Value>) -> Option<&str> {
        v.and_then(serde_json::Value::as_str)
    }
    let args = &job.args;
    let nested = args.get("asset");
    let named_asset = text(nested.and_then(|a| a.get("asset_id")))
        .or_else(|| text(args.get("asset_id")))
        .or(job.asset_id.as_deref());
    let named_project = text(nested.and_then(|a| a.get("project")))
        .or_else(|| text(args.get("project")))
        .or(job.project.as_deref());
    (same(named_asset, asset_id) && same(named_project, project))
        || (same(job.asset_id.as_deref(), asset_id) && same(job.project.as_deref(), project))
}

/// How a path's existing part is resolved to its final path: `std::fs::canonicalize` in the
/// core (through `GetFinalPathNameByHandleW`), a fake in tests.
type Canonicalize<'a> = &'a dyn Fn(&std::path::Path) -> std::io::Result<std::path::PathBuf>;

/// `path` lexically normalised: under `root` when relative, `/` as `\`, the `\\?\` prefix gone,
/// `.` and `..` parts applied, each component's trailing dots and spaces stripped as Win32 strips
/// them. The head (prefix and root) and the names. `None` for a `..` above the head, and for a
/// path that [`holds_a_colon`]: rebuilding it part by part would read that part as a drive,
/// which replaces everything before it.
fn lexical(root: &std::path::Path, path: &str) -> Option<(std::path::PathBuf, Vec<String>)> {
    use std::path::{Component, PathBuf};
    if holds_a_colon(path) {
        return None;
    }
    let text = path.replace('/', "\\");
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text).to_string();
    let given = PathBuf::from(&text);
    let joined = if given.is_absolute() {
        given
    } else {
        root.join(given)
    };
    let mut head = PathBuf::new();
    let mut parts: Vec<String> = Vec::new();
    for c in joined.components() {
        match c {
            Component::Prefix(_) | Component::RootDir => head.push(c.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::Normal(name) => {
                let name = name.to_string_lossy();
                let trimmed = name.trim_end_matches(['.', ' ']);
                if !trimmed.is_empty() {
                    parts.push(trimmed.to_string());
                }
            }
        }
    }
    Some((head, parts))
}

/// Whether `path` holds a `:` anywhere but a drive path's own (`X:\` or `X:/` at its start,
/// after a `\\?\` prefix): in a later part, as a drive-relative prefix (`Z:x`), or as an
/// alternate data stream.
fn holds_a_colon(path: &str) -> bool {
    let text = path.replace('/', "\\");
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let drive_colon = lil_platform::paths::is_drive_absolute(text).then_some(1);
    text.char_indices()
        .any(|(i, c)| c == ':' && Some(i) != drive_colon)
}

/// `path` as Windows reaches it ([`lexical`], then the deepest part that exists replaced by
/// its final path through `canonicalize`), so 8.3 short names and junctions resolve to the
/// folder they name (review M-1). `Ok(None)` when no part of it exists.
///
/// # Errors
/// A part that exists can't be resolved (any error but "not found"): the caller fails closed.
fn final_form(
    root: &std::path::Path,
    path: &str,
    canonicalize: Canonicalize<'_>,
) -> std::io::Result<Option<std::path::PathBuf>> {
    use std::path::PathBuf;
    let Some((head, parts)) = lexical(root, path) else {
        return Ok(None);
    };
    for keep in (0..=parts.len()).rev() {
        let mut existing = head.clone();
        existing.extend(&parts[..keep]);
        match canonicalize(&existing) {
            Ok(found) => {
                let text = found.to_string_lossy().into_owned();
                let mut out = PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text));
                out.extend(&parts[keep..]);
                return Ok(Some(out));
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(None)
}

/// `held` relative to `root`, with `/` separators, when it is inside it; compared without
/// regard to case.
fn workspace_relative(root: &std::path::Path, held: &std::path::Path) -> Option<String> {
    let key = |c: std::path::Component| c.as_os_str().to_string_lossy().to_lowercase();
    let root_parts: Vec<String> = root.components().map(key).collect();
    let held_parts: Vec<std::path::Component> = held.components().collect();
    if held_parts.len() < root_parts.len()
        || held_parts
            .iter()
            .zip(&root_parts)
            .any(|(a, b)| key(*a) != *b)
    {
        return None;
    }
    Some(
        held_parts[root_parts.len()..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

/// Whether the hold path `hold` uses the asset folder `folder` (workspace-relative, lower case)
/// of the workspace at `root`: its plain form ([`lexical`]) or its final form ([`final_form`])
/// is the folder or lies under it (re-review N-1: a junction inside the folder that leads out of
/// the workspace still counts by its plain path). Fails closed: `true` when the workspace root,
/// or a part of the hold path that exists, can't be resolved, and `true` with nothing looked up
/// for a hold path that [`holds_a_colon`] (whichever folder is asked about).
fn hold_uses_folder(
    root: &std::path::Path,
    folder: &str,
    hold: &str,
    canonicalize: Canonicalize<'_>,
) -> bool {
    if holds_a_colon(hold) {
        return true;
    }
    let under = |base: &std::path::Path, path: &std::path::Path| {
        workspace_relative(base, path).is_some_and(|rel| {
            let rel = rel.to_lowercase();
            rel == folder || rel.starts_with(&format!("{folder}/"))
        })
    };
    let joined = |(head, parts): (std::path::PathBuf, Vec<String>)| {
        let mut path = head;
        path.extend(parts);
        path
    };
    if let (Some(plain_root), Some(plain)) = (lexical(root, ""), lexical(root, hold))
        && under(&joined(plain_root), &joined(plain))
    {
        return true;
    }
    let final_root = match final_form(root, "", canonicalize) {
        Ok(Some(found)) => found,
        _ => return true,
    };
    match final_form(&final_root, hold, canonicalize) {
        Ok(Some(found)) => under(&final_root, &found),
        Ok(None) => false,
        Err(_) => true,
    }
}

impl crate::tools::AssetUse for ServerAssetUse {
    fn in_use<'a>(
        &'a self,
        workspace: &'a crate::workspace::OpenWorkspace,
        project: &'a str,
        asset_id: &'a str,
    ) -> futures_util::future::BoxFuture<
        'a,
        Result<Option<crate::tools::InUse>, lil_protocol::ErrorBody>,
    > {
        use crate::tools::InUse;
        Box::pin(async move {
            if workspace
                .store
                .version_lock(project, asset_id)
                .try_lock()
                .is_err()
            {
                return Ok(Some(InUse::Signoff));
            }
            let open = crate::jobs::record::open_rows(&workspace.state)
                .await
                .map_err(|e| {
                    tracing::error!(error = %e, "the jobs couldn't be read for asset.trash's in-use check");
                    lil_protocol::ErrorBody::new(
                        &lil_protocol::codes::STATE_UNAVAILABLE,
                        "Whether a job uses this asset can't be told (the workspace's state \
                         database failed), so it isn't moved to the trash.",
                        "",
                    )
                })?;
            if open.iter().any(|j| job_names_asset(j, project, asset_id)) {
                return Ok(Some(InUse::Job));
            }
            let folder = format!("projects/{project}/assets/{asset_id}").to_lowercase();
            // A relative path is a hold of this workspace (or a loose one); an absolute path
            // counts from any workspace's hold (review M-1): it names the folder it reaches.
            let own: Vec<String> = self
                .holds
                .list_for(Some(&workspace.ws.id))
                .into_iter()
                .map(|h| h.path)
                .collect();
            let absolute = self
                .holds
                .list()
                .into_iter()
                .map(|h| h.path)
                .filter(|p| std::path::Path::new(&p.replace('/', "\\")).is_absolute());
            let paths: Vec<String> = own.into_iter().chain(absolute).collect();
            let root = workspace.ws.path.clone();
            let held = tokio::task::spawn_blocking(move || {
                paths
                    .iter()
                    .any(|p| hold_uses_folder(&root, &folder, p, &|at| std::fs::canonicalize(at)))
            })
            .await
            .unwrap_or(true);
            if held {
                return Ok(Some(InUse::Hold));
            }
            Ok(None)
        })
    }
}

/// A core that is serving.
///
/// Its shutdown (ARCH-021) runs in a supervisor task once a drain begins: the lifecycle's
/// wait and shutdown steps ([`Lifecycle::run_shutdown`]), then the state databases are closed
/// (the queued jobs run, the actors stop), and only then is the pipe closed. A new core can
/// claim the pipe only after this one has stopped writing `state.db`, so its clean-up of
/// stale `running` idempotency rows never races calls of this one.
#[derive(Debug)]
pub struct RunningCore {
    pipe: String,
    lifecycle: Arc<Lifecycle>,
    state: Arc<StateRegistry>,
    /// The workspaces this core serves (ARCH-028).
    hub: Arc<WorkspaceHub>,
    /// The event bus (ARCH-032).
    events: Arc<EventBus>,
    /// The hardware telemetry (CORE-059).
    telemetry: Arc<Telemetry>,
    /// The gates `test.block` waits on (test channels).
    test_gates: Arc<TestGates>,
    /// Each session's active project (ARCH-088), shared with the dispatcher.
    active_projects: Arc<ActiveProjects>,
    /// The confirmations (ARCH-052–055).
    confirm: Arc<Confirm>,
    /// The hidden session-end window; `None` if it could not be created.
    session_end: Option<Arc<SessionEndWatcher>>,
    /// The fullscreen poll and the sleep log (P4a-R6, ARCH-127).
    desktop_watch: Arc<DesktopWatch>,
    /// The desktop settings (`desktop.get`, `app/desktop.set`).
    desktop_settings: Arc<DesktopSettingsStore>,
    /// The verified apps' processes, while they are connected (P4a-R7).
    ui_apps: Arc<UiApps>,
    /// The toasts and the confirmations' notification path (APP-146).
    notifier: Arc<Notifier>,
    /// The dispatcher the router serves `tools/*` with, kept private: only its registry is
    /// exposed, to tests ([`RunningCore::registry`]).
    dispatcher: Dispatcher,
    /// The supervisor: ends with the shutdown's report.
    shutdown: JoinHandle<ShutdownReport>,
}

impl RunningCore {
    /// The pipe the core serves.
    pub fn pipe_name(&self) -> &str {
        &self.pipe
    }

    /// The core's databases: the suite `state.db` and the workspace ones.
    pub fn state(&self) -> &Arc<StateRegistry> {
        &self.state
    }

    /// The event bus.
    pub fn events(&self) -> &Arc<EventBus> {
        &self.events
    }

    /// The hardware telemetry.
    pub fn telemetry(&self) -> &Arc<Telemetry> {
        &self.telemetry
    }

    /// The workspace hub.
    pub fn hub(&self) -> &Arc<WorkspaceHub> {
        &self.hub
    }

    /// The gates of the test-channel tool `test.block`: in-process tests open them.
    pub fn test_gates(&self) -> &TestGates {
        &self.test_gates
    }

    /// Each session's active project (ARCH-088): set by calls that name a project, forgotten
    /// when the session's connection closes.
    pub fn active_projects(&self) -> &Arc<ActiveProjects> {
        &self.active_projects
    }

    /// The confirmations: pending ones, answers, the apps that can answer.
    pub fn confirm(&self) -> &Arc<Confirm> {
        &self.confirm
    }

    /// Tests only: the registry the core serves, every tool with its core-internal meta
    /// (P4b-R33), for in-process tests that check the full server registry. Nothing else
    /// should read it from here; calls go through the pipe.
    #[doc(hidden)]
    pub fn registry(&self) -> &Registry {
        self.dispatcher.registry()
    }

    /// The fullscreen poll and the sleep log.
    pub fn desktop_watch(&self) -> &Arc<DesktopWatch> {
        &self.desktop_watch
    }

    /// The desktop settings.
    pub fn desktop_settings(&self) -> &Arc<DesktopSettingsStore> {
        &self.desktop_settings
    }

    /// The verified apps' processes, while they are connected.
    pub fn ui_apps(&self) -> &Arc<UiApps> {
        &self.ui_apps
    }

    /// The notifier (APP-146).
    pub fn notifier(&self) -> &Arc<Notifier> {
        &self.notifier
    }

    /// Idle accounting, drains and shutdown steps.
    pub fn lifecycle(&self) -> &Arc<Lifecycle> {
        &self.lifecycle
    }

    /// Asks the core to exit when safe (`core/drain`, ARCH-023).
    pub fn request_drain(&self) {
        self.lifecycle.begin_drain(DrainReason::Requested);
    }

    /// Sends `msg` to the core's own session-end window, as Windows would (tests). `End`
    /// blocks until the shutdown is complete or [`crate::lifecycle::SESSION_END_BUDGET`] is
    /// spent, so call it from outside the core's runtime. `false` if the core has no window.
    pub fn simulate_session_end(&self, msg: SessionEndSim) -> bool {
        self.session_end.as_ref().is_some_and(|w| w.simulate(msg))
    }

    /// Waits until the core has shut down. The report's `reason` says why (ruling P10) and
    /// its `exit_code` is the process exit code; its `steps` end with `state.close` and
    /// `pipe.close`.
    pub async fn wait(self) -> ShutdownReport {
        match self.shutdown.await {
            Ok(report) => report,
            Err(e) => {
                tracing::error!(error = %e, "the shutdown supervisor ended abnormally");
                ShutdownReport {
                    reason: DrainReason::Fatal(format!("the shutdown supervisor ended: {e}")),
                    steps: Vec::new(),
                    abandoned_calls: 0,
                }
            }
        }
    }
}

/// Claims the channel's pipe, then serves it. Must be called inside a tokio runtime.
pub async fn start(cfg: CoreConfig) -> Result<RunningCore, CoreExit> {
    let listener = claim_pipe(&cfg.env.pipe_name())?;
    start_claimed(cfg, listener).await
}

/// [`start`] with the pipe already claimed: the binary claims it before it opens its log
/// (a core that loses the claim touches nothing).
///
/// Opens the suite `state.db` before serving (only the core that owns the pipe opens it, so
/// it may release the `running` rows of an earlier core). A newer database is
/// [`CoreExit::StateTooNew`], a damaged one [`CoreExit::StateDamaged`], one with a hot
/// rollback journal [`CoreExit::StateHotJournal`], anything else [`CoreExit::Startup`]; each
/// is logged with the path, nothing on disk is changed, and the pipe is released as this
/// returns.
///
/// Then it serves, opens the default workspace in the background (a failure is logged; the
/// first call in it tries again), ticks the idle check every [`IDLE_TICK`] (or `idle_after`,
/// if a test channel set it shorter), watches the session end and, on a test channel, the
/// test parent. Each of these begins a fatal drain, after which the core exits 4
/// ([`ShutdownReport::exit_code`]): a state actor that dies (QA-012); a pipe instance that
/// cannot be created (every connection needs a new one, made before the connected instance is
/// handed over; the first is the claimed one); a test parent that is running but cannot be
/// watched (opening it fails other than with `NotFound`, or waiting for it fails).
pub async fn start_claimed(cfg: CoreConfig, listener: Listener) -> Result<RunningCore, CoreExit> {
    let pipe = listener.name().to_string();
    let lifecycle = Lifecycle::new(cfg.clock.clone(), cfg.idle_after);
    let on_fatal: OnFatal = {
        let lifecycle = lifecycle.clone();
        Arc::new(move |what: &str| {
            tracing::error!(what, "fatal error; the core stops");
            lifecycle.begin_drain(DrainReason::Fatal(what.to_string()));
        })
    };
    test_start_gate(&cfg.env).await;
    let state = match open_suite_state(&cfg.env, on_fatal) {
        Ok(state) => Arc::new(state),
        Err(exit) => {
            drop(listener);
            return Err(exit);
        }
    };
    let test_gates = Arc::new(TestGates::new());
    let events = Arc::new(EventBus::new(cfg.clock.clone()));
    let hub = WorkspaceHub::new(
        cfg.env.clone(),
        state.clone(),
        events.clone(),
        cfg.clock.clone(),
        cfg.ids.clone(),
        cfg.failpoints.clone(),
        cfg.probe.clone(),
        cfg.watch.clone(),
    );
    // The live topics' snapshots (ARCH-044): `asset:` and `project:`.
    crate::tools::register_snapshots(&events, &hub);
    // A deleted asset's pick log copies go when maintenance purges it (CORE-176).
    crate::tools::pick_log::register_purge_hook(&hub);
    let telemetry = start_telemetry(&cfg, &events).await;
    telemetry::register_snapshot(&events, &telemetry);
    // The asset services' late-bound slots (P4b-R32): the asset tools keep them; `asset_use`
    // is filled once the jobs exist (Task 11), and `thumbs` here, with the thumbnail cache.
    let asset_services = AssetServices::unwired();
    let thumbs = ThumbService::new(
        hub.clone(),
        events.clone(),
        ThumbOptions {
            slow: cfg.thumb_slow,
            cap_bytes: crate::interchange::thumbs::cap_bytes(thumbnail_cache_cap_mib(&cfg.env)),
            ..ThumbOptions::default()
        },
    );
    let _ = asset_services.thumbs.set(thumbs.clone());
    let mut registry = core_registry(
        cfg.test_tools,
        &test_gates,
        &state,
        &hub,
        &cfg.env,
        &cfg.probe,
        Arc::new(cfg.git_env.clone()),
        &asset_services,
    );
    // A restored resource's new id inside its file (CORE-037): `tools` never names `resources`.
    let _ = asset_services
        .resource_ids
        .set(Arc::new(crate::resources::ResourceIdEdit));
    register_telemetry_tools(&mut registry, &telemetry);
    // The meter (CORE-069): usage records, stage 8, the jobs' energy and local work.
    let meter = Meter::new(
        state.clone(),
        cfg.env.clone(),
        cfg.clock.clone(),
        cfg.ids.clone(),
        events.clone(),
        telemetry.clone(),
        power_settings(&cfg.env),
        cfg.failpoints.clone(),
    );
    register_meter_tools(&mut registry, &meter, cfg.test_tools);
    // The caps (CORE-085–092): stage 5's cap half, the reserve stage, the settles, `caps.get`
    // and `app/caps.set`.
    let caps = Caps::new(
        state.clone(),
        cfg.env.clone(),
        cfg.clock.clone(),
        events.clone(),
        cfg.failpoints.clone(),
        cfg.ids.clone(),
    );
    register_caps_tools(&mut registry, &caps);
    // The holds and the handler registry follow the connections (see `ConnObserver`).
    let holds = Holds::new(cfg.clock.clone());
    register_doc_tools(&mut registry, &holds);
    let test_holds = Arc::new(TestHolds::default());
    if cfg.test_tools {
        register_test_hold(&mut registry, &holds, &test_holds);
    }
    let interchange = Interchange::new(core_dir(), cfg.env.clone());
    register_interchange_tools(&mut registry, &interchange);
    if cfg.test_tools {
        register_hw_tick(&mut registry, telemetry.clone());
    }
    // The engines need the jobs, which the dispatcher builds: their tools find them here.
    let engine_slot = EnginesSlot::default();
    register_engine_tools(&mut registry, &engine_slot);
    // An agent may import from the owned engine's output folder (CORE-029).
    let _ = asset_services
        .engine_output
        .set(Arc::new(EnginesOutput(engine_slot.clone())));
    // The ComfyUI inbox (CORE-179, P4b-R32): its tools here, before the dispatcher; it learns
    // the owned engine's output folder from the engines' slot, filled below.
    let inbox = Inbox::new(
        hub.clone(),
        events.clone(),
        Arc::new(EnginesOutput(engine_slot.clone())),
        asset_services.thumbs.clone(),
        InboxOptions {
            watch_output: watch_output(&cfg.env),
            stable: cfg.inbox_stable.unwrap_or(STABLE_WAIT),
        },
    );
    register_inbox_tools(&mut registry, &inbox);
    // The thumbnail clean-up keeps the cache entries of the inbox's files (APP-038).
    thumbs.add_live_source(Arc::new(|open| Box::pin(crate::inbox::live_hashes(open))));
    if cfg.test_tools {
        register_engine_test_tools(&mut registry);
    }
    // The diagnostics (P4a-R24): recent errors from the dispatcher, the bundle, and the
    // versions of the apps that say hello.
    let diagnostics = Diagnostics::new(
        cfg.env.clone(),
        cfg.clock.clone(),
        events.clone(),
        DiagnosticsSources {
            telemetry: Some(telemetry.clone()),
            engines: Some(engine_slot.clone()),
        },
    );
    register_diagnostics_tools(&mut registry, &diagnostics);
    register_thumbs_tools(&mut registry, &thumbs);
    // The desktop (P4a-R24): the real one on stable and dev, the fake on test channels, so no
    // test reads the real desktop or holds a real power request (QA-038).
    let fake_desktop = cfg.test_tools.then(|| {
        let fake = Arc::new(FakeDesktop::new());
        // As before the notification setup: no toast can reach you until a test sets it up.
        fake.set_handlers(HandlerState::Missing);
        fake
    });
    let desktop: Arc<dyn Desktop> = match &fake_desktop {
        Some(fake) => fake.clone(),
        None => real_desktop(&cfg.env),
    };
    let desktop_settings = DesktopSettingsStore::load(
        cfg.env.clone(),
        desktop.clone(),
        // The folder identity trusts apps from: the installed one on stable.
        cfg.env
            .install_dir()
            .unwrap_or_else(core_dir)
            .join(crate::identity::APP_EXES[0].0),
        cfg.clock.clone(),
        cfg.ids.clone(),
        events.clone(),
        cfg.failpoints.clone(),
    );
    register_desktop_tools(&mut registry, &desktop_settings);
    let ui_apps = Arc::new(UiApps::default());
    if let Some(fake) = &fake_desktop {
        register_test_desktop(
            &mut registry,
            fake.clone(),
            ui_apps.clone(),
            desktop_settings.clone(),
        );
    }
    // The fullscreen poll (CORE-160, APP-146), shared by the auto-pause and the quiet mode.
    let desktop_watch = DesktopWatch::start(
        desktop.clone(),
        cfg.clock.clone(),
        cfg.desktop_poll.unwrap_or(crate::desktop::POLL_EVERY),
        events.clone(),
    );
    // The notifier (APP-146): the toasts, and the confirmations' notification path.
    let notifier = Notifier::start(NotifierParts {
        desktop: desktop.clone(),
        watch: desktop_watch.clone(),
        settings: desktop_settings.clone(),
        events: events.clone(),
        apps: ui_apps.clone(),
        env: cfg.env.clone(),
        clock: cfg.clock.clone(),
        ids: cfg.ids.clone(),
    })
    .await;
    interchange.set_notifier(notifier.clone());
    // The confirmations (ARCH-052–055): stage 5's confirm half, answered by the apps, or
    // waiting for you through the notifier's toasts.
    let path: Arc<dyn NotificationPath> = notifier.clone();
    let confirm = Confirm::new(
        state.clone(),
        events.clone(),
        cfg.clock.clone(),
        cfg.ids.clone(),
        UiPresence::new(),
        path,
        cfg.confirm_lifetime,
        MCP_CONFIRMATION,
        cfg.failpoints.clone(),
    );
    confirm.set_caps(caps.clone());
    notifier.set_confirm(&confirm);
    match confirm.load(state.suite()).await {
        Ok(0) => {}
        Ok(n) => tracing::info!(count = n, "pending confirmations of an earlier core run"),
        Err(e) => {
            tracing::error!(error = %e, "the pending confirmations could not be read; a retry with its token finds each")
        }
    }
    confirm.reconcile_toasts();
    let display = {
        let caps = caps.clone();
        Arc::new(move || caps.display_currency())
    };
    let hooks = PipelineHooks {
        estimate: Arc::new(ToolEstimates::new(display)),
        confirm: AgentConfirm::new(confirm.clone()),
        reserve: caps.clone(),
        meter: Arc::new(MeterSettle::new(meter.clone()).with_caps(caps.clone())),
        ..PipelineHooks::plan2()
    };
    // The Libraries: the personal scope's folder and its trash, purged in the background.
    let personal = Arc::new(Personal::new(
        cfg.env.data_dir().join("resources"),
        cfg.clock.clone(),
        cfg.ids.clone(),
        cfg.probe.clone(),
    ));
    register_resource_tools(
        &mut registry,
        &Arc::new(Resources::new(personal.clone(), cfg.clock.clone())),
    );
    // The backups (Appendix L): their tools, the `backups` topic's snapshot, and below, once
    // the jobs exist, `backup.run`'s job and its completion.
    let backups = Backups::new(BackupParts {
        env: cfg.env.clone(),
        shared: cfg.backup.clone(),
        setup: cfg.backup_setup.clone(),
        states: state.clone(),
        clock: cfg.clock.clone(),
        events: events.clone(),
        fp: cfg.failpoints.clone(),
    });
    register_backup_tools(&mut registry, &backups);
    // Each workspace opened read-write releases the keys pending there before it serves
    // (Appendix L "The recovery sheet"); those it can't are refused, and tried again.
    {
        let backups = backups.clone();
        hub.set_keys_hook(Arc::new(move |workspace, state| {
            let backups = backups.clone();
            Box::pin(async move { backups.release_pending(&workspace, &state).await })
        }));
    }
    crate::tools::register_backup_snapshot(&events, &backups);
    // The integrity pass (OPS-109): its tools here; below, once the dispatcher and the jobs
    // exist, the calls it hears of, its job and its idle-time steps.
    let integrity = Integrity::new(IntegrityParts {
        hub: hub.clone(),
        states: state.clone(),
        probe: cfg.probe.clone(),
        fp: cfg.failpoints.clone(),
        clock: cfg.clock.clone(),
        events: events.clone(),
        lock: cfg.backup.lock.clone(),
        timing: cfg.integrity,
    });
    register_integrity_tools(&mut registry, &integrity);
    spawn_personal_maintenance(personal);
    let dispatcher = Dispatcher::new(
        registry,
        hooks,
        state.clone(),
        events.clone(),
        hub.clone(),
        cfg.ids.clone(),
        cfg.clock.clone(),
        lifecycle.clone(),
    );
    dispatcher.set_error_sink(diagnostics.clone());
    dispatcher.set_call_observer(integrity.activity());
    let active_projects = dispatcher.active_projects().clone();
    let jobs = dispatcher.jobs().clone();
    // `asset.trash`'s in-use check (P4b-R32), right after the jobs exist: until now its slot was
    // empty, and an empty slot refuses (fail closed).
    let _ = asset_services.asset_use.set(Arc::new(ServerAssetUse {
        holds: holds.clone(),
    }));
    notifier.set_jobs(&jobs).await;
    // Whether a suite window is in front as each job ends, before its final row (P4a-R7).
    {
        let notifier = Arc::downgrade(&notifier);
        jobs.set_end_hook(Arc::new(move |id: &crate::jobs::JobId| {
            if let Some(notifier) = notifier.upgrade() {
                notifier.job_ending(id);
            }
        }));
    }
    // One restart-hold toast per recovery that holds jobs not counted in one yet (P4a-R41;
    // owner decision 2026-10-26: once per held batch, kept in the suite state.db), set before
    // any recovery.
    notifier.set_state(state.suite_db());
    {
        let notifier = notifier.clone();
        jobs.set_restart_hold_sink(Arc::new(move |held: Vec<crate::jobs::JobId>| {
            let notifier = notifier.clone();
            tokio::spawn(async move {
                let outcome = notifier.restart_held(&held).await;
                tracing::info!(held = held.len(), outcome = ?outcome, "the restart hold's toast");
            });
        }));
    }
    // The estimate each job takes at submission, from the telemetry's history (CORE-161).
    let display = {
        let caps = caps.clone();
        Arc::new(move || caps.display_currency())
    };
    jobs.set_estimator(Estimator::new(
        telemetry.clone(),
        &power_settings(&cfg.env),
        display,
    ));
    if cfg.test_tools {
        jobs.register(Arc::new(TestJobHandler::new(test_gates.clone())));
    }
    let backup_job = RunJob::new(&backups);
    jobs.register(backup_job.clone());
    let restore_job = RestoreJob::new(&backups);
    jobs.register(restore_job.clone());
    integrity.set_jobs(&jobs);
    jobs.register(IntegrityJob::new(&integrity));
    jobs.set_preempt_agent_batches(preempt_agent_batches(&cfg.env));
    // The stall rule (ARCH-072): checked every 5 s while the core serves.
    jobs.set_stall_after(cfg.stall_after);
    jobs.spawn_stall_check(lifecycle.drain_token());
    // The engines (ARCH-064): they register the node-install handler, and are the scheduler's
    // engine processes and unload (ARCH-071).
    let engines = Engines::new(
        cfg.env.clone(),
        jobs.clone(),
        telemetry.clone(),
        events.clone(),
        cfg.clock.clone(),
        cfg.failpoints.clone(),
        meter.clone(),
        cfg.sockets.clone(),
    );
    let _ = engine_slot.set(engines.clone());
    engines.startup().await;
    // The inbox checks the output folder again when the engine becomes ready or stops.
    let mut ready = engines.comfy().ready_rx();
    let kicked = inbox.clone();
    let until = lifecycle.drain_token();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                () = until.cancelled() => break,
                changed = ready.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    kicked.kick();
                }
            }
        }
    });
    inbox.spawn(lifecycle.drain_token());
    jobs.set_admission(GpuScheduler::new(telemetry.clone(), engines.clone()));
    // ComfyUI's models folder is measured with the workspace (CORE-061).
    let models = engines
        .comfy_config()
        .and_then(|c| c.root.as_ref())
        .map(|root| root.join("models"));
    if models.is_some() {
        telemetry.set_sizes_probe(telemetry::sizes_probe(None, models.clone()));
    }
    let kicked = Arc::downgrade(&jobs);
    telemetry.on_sample(Box::new(move || {
        if let Some(jobs) = kicked.upgrade() {
            jobs.kick();
        }
    }));
    jobs.stop_on_drain(lifecycle.drain_token());
    // Completions (Meter, then Caps) and the reservation hand-over are set before the recovery:
    // it runs the completions of jobs that never started.
    jobs.add_completion(meter.clone());
    jobs.add_completion(caps.clone());
    // A job's final failure is a recent error (Checkpoint A ruling).
    jobs.add_completion(diagnostics.clone());
    // A backup run that ended without running lets the backup lock go.
    jobs.add_completion(backup_job);
    jobs.add_completion(restore_job);
    jobs.set_reservations(caps.clone());
    // A dead core's held reservations, decided by its calls' usage rows before the meter's
    // recovery removes them (CORE-088); then the usage rows a dead core left become `pending`
    // lines (CORE-071), but only after a successful repair, so a failed repair finds the rows
    // again at the next start (ruling P3-R33).
    let start = caps.repair_then_recover(&meter).await;
    match start.repaired {
        Ok(0) => {}
        Ok(n) => tracing::warn!(
            count = n,
            "cap reservations of an earlier core run were repaired"
        ),
        Err(e) => {
            tracing::error!(code = %e.code, error = %e.message, "the cap reservations could not be repaired; they stay held, and the suite's usage rows stay, until the next start")
        }
    }
    match start.recovered {
        None | Some(Ok(0)) => {}
        Some(Ok(n)) => tracing::warn!(
            count = n,
            "usage records of an earlier core run were written"
        ),
        Some(Err(e)) => {
            tracing::error!(code = %e.code, error = %e.message, "the suite's pending usage rows could not be recovered; the next start tries again")
        }
    }
    match jobs.recover_suite().await {
        Ok(marked) if !marked.is_empty() => tracing::warn!(
            count = marked.len(),
            "suite jobs of an earlier core run are interrupted; none runs again"
        ),
        Ok(_) => {}
        Err(e) => {
            tracing::error!(code = %e.code, error = %e.message, "the suite jobs could not be recovered; the first job call tries again")
        }
    }
    // A dead core's held job reservations, decided by their jobs once those are recovered.
    match caps.repair_jobs().await {
        Ok(0) => {}
        Ok(n) => tracing::warn!(
            count = n,
            "job cap reservations of an earlier core run were repaired"
        ),
        Err(e) => {
            tracing::error!(code = %e.code, error = %e.message, "the job cap reservations could not be repaired; they stay held until the next start")
        }
    }
    lifecycle.add_blocker(jobs.clone());
    // The auto-pause and keep-awake (CORE-160, ARCH-127).
    let autopause = start_autopause(&desktop_watch, jobs.clone(), desktop_settings.current());
    let keep_awake = start_keep_awake(desktop, jobs.clone(), desktop_settings.current());
    // Outside ComfyUI jobs keep the core up, and a running one holds a requested drain only
    // (ARCH-020, ARCH-023, ARCH-069); the poller runs while the engine is ready.
    let outside = engines.outside_watch();
    outside.follow_drain(&lifecycle);
    lifecycle.add_blocker(outside);
    engines.observe();
    lifecycle.add_blocker(confirm.clone());
    lifecycle.add_shutdown_step(engines.cancel_prompts_step());
    lifecycle.add_shutdown_step(jobs.persist_interrupted_step());
    lifecycle.add_shutdown_step(engines.stop_engines_step());
    let tools_dispatcher = dispatcher.clone();
    // The backup operations and the secret store: `backup/password`'s guard (Appendix L). A
    // test channel's store is in memory, so no test core reaches Credential Manager (OPS-090).
    let backup_operations = cfg.backup.operations.clone();
    let backup_secrets = cfg.backup.secrets.clone();
    let mut router = RpcRouter::new(&cfg, &pipe, dispatcher, confirm.clone())
        .with_caps(caps.clone())
        .with_desktop(desktop_settings.clone())
        .with_thumbs(thumbs.clone())
        .with_backup(backup_operations, backup_secrets)
        .with_backups(backups.clone())
        .with_observer(ui_apps.clone())
        .with_observer(holds)
        .with_observer(interchange)
        .with_observer(diagnostics)
        .with_observer(Arc::new(AppTracker::new(telemetry.clone())));
    if cfg.test_tools {
        router = router.with_observer(test_holds);
    }
    let router: Arc<dyn Router> = Arc::new(router);
    // A new backup drive whose recovery sheet an earlier core never knew to reach the app that
    // asked is hidden before any call can back up to it, list or restore from it, and its add's
    // key released here when it is in the suite state.db; a workspace's key waits for that
    // workspace's read-write open, which releases it before the workspace serves anything (the
    // keys hook above, tried again every minute by `retry_keys`), so no retry replays the
    // add's stored `ok`. Once the core serves, the drive is checked, as
    // restic's password command asks the core (Appendix L "The recovery sheet").
    let unseen = backups.hide_unseen(&hub).await;
    let stats = Arc::new(ServerStats::default());
    let stop = CancellationToken::new();
    let serving = tokio::spawn(serve_with(
        listener,
        router,
        stats,
        stop.clone(),
        cfg.pipe_instance_fault.clone(),
    ));
    {
        let (backups, hub, until) = (backups.clone(), hub.clone(), lifecycle.drain_token());
        tokio::spawn(async move { backups.retry_keys(&hub, &until).await });
    }
    {
        // The left drives' retry runs for as long as the core serves: a live undo may leave one
        // too.
        let (backups, hub, until) = (backups.clone(), hub.clone(), lifecycle.drain_token());
        tokio::spawn(async move {
            backups.undo_unseen(unseen).await;
            backups.retry_left(&hub, &until).await;
        });
    }

    if let Some(ws) = hub.default_ref() {
        let (hub, jobs, telemetry) = (hub.clone(), jobs.clone(), telemetry.clone());
        let confirm = confirm.clone();
        let models = models.clone();
        let meter = meter.clone();
        let caps = caps.clone();
        tokio::spawn(async move {
            match hub.open(&ws).await {
                Err(e) => {
                    tracing::warn!(workspace = %ws.path.display(), code = %e.code, error = %e.message, "the default workspace didn't open at start");
                }
                Ok(open) => {
                    if let Err(e) = jobs.recover_workspace(&open).await {
                        tracing::warn!(workspace = %ws.path.display(), code = %e.code, "the workspace's jobs could not be recovered; its first job call tries again");
                    }
                    // The meter's recovery only after a successful repair (ruling P3-R33).
                    let start = caps.repair_then_recover_workspace(&meter, &open).await;
                    if let Err(e) = start.repaired {
                        tracing::warn!(workspace = %ws.path.display(), code = %e.code, "the workspace's cap reservations could not be repaired; they stay held, and its usage rows stay, until the next start");
                    }
                    if let Some(Err(e)) = start.recovered {
                        tracing::warn!(workspace = %ws.path.display(), code = %e.code, "the workspace's pending usage rows could not be recovered; the next start tries again");
                    }
                    if let Err(e) = confirm.load(&open.state).await {
                        tracing::warn!(workspace = %ws.path.display(), error = %e, "the workspace's pending confirmations could not be read");
                    }
                    confirm.reconcile_toasts();
                    telemetry.set_sizes_probe(telemetry::sizes_probe(
                        Some(open.ws.path.clone()),
                        models,
                    ));
                    telemetry::profile::spawn_check(telemetry, &open);
                }
            }
        });
    }
    // The integrity pass's idle-time steps, until the drain.
    integrity.spawn_idle(lifecycle.drain_token());
    // The thumbnail clean-up: its first pass waits for the default workspace's first reconcile.
    thumbs.spawn_clean_up(lifecycle.drain_token());
    // At the drain, thumbnail reads, hashes and renders stop at their next check.
    thumbs.stop_on(lifecycle.drain_token());
    let mut helpers = vec![
        tokio::spawn(tick_idle(lifecycle.clone(), cfg.idle_after)),
        tokio::spawn(sweep_confirmations(confirm.clone())),
    ];
    if let Some(pid) = cfg.test_parent_pid.filter(|_| cfg.test_tools) {
        helpers.push(tokio::spawn(watch_test_parent(
            pid,
            lifecycle.clone(),
            cfg.parent_watch_fault.clone(),
        )));
    }
    let session_end = match SessionEndWatcher::start() {
        Ok((watcher, messages)) => {
            helpers.push(tokio::spawn(watch_session_end(messages, lifecycle.clone())));
            if let Some(power) = watcher.power_events() {
                helpers.push(tokio::spawn(watch_power(power, desktop_watch.clone())));
            }
            Some(Arc::new(watcher))
        }
        Err(e) => {
            tracing::warn!(error = %e, "no session-end window; a logoff will not drain the core");
            None
        }
    };
    let shutdown = tokio::spawn(supervise(Supervised {
        lifecycle: lifecycle.clone(),
        state: state.clone(),
        hub: hub.clone(),
        stop,
        serving,
        helpers,
        telemetry: telemetry.clone(),
        session_end: session_end.clone(),
        desktop_tasks: (autopause, keep_awake),
    }));
    tracing::info!(pipe = %pipe, channel = %cfg.env.channel(), "core serving");
    Ok(RunningCore {
        pipe,
        lifecycle,
        state,
        hub,
        events,
        telemetry,
        test_gates,
        active_projects,
        confirm,
        session_end,
        desktop_watch,
        desktop_settings,
        ui_apps,
        notifier,
        dispatcher: tools_dispatcher,
        shutdown,
    })
}

/// Tracks each verified `ui:*` connection's process in the telemetry with role `app` while it
/// is connected (P4a-R27): Hardware's "who's using the GPU" shows the app, and a later plan's
/// RAM admission reads its working set. A process with two connections stays tracked until
/// both closed; a connection whose process Windows didn't report (pid 0) isn't tracked.
struct AppTracker {
    telemetry: Arc<Telemetry>,
    /// Each tracked connection's process.
    conns: std::sync::Mutex<HashMap<u64, u32>>,
}

impl AppTracker {
    fn new(telemetry: Arc<Telemetry>) -> AppTracker {
        AppTracker {
            telemetry,
            conns: std::sync::Mutex::new(HashMap::new()),
        }
    }

    fn conns(&self) -> std::sync::MutexGuard<'_, HashMap<u64, u32>> {
        self.conns
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl ConnObserver for AppTracker {
    fn ready(&self, conn_id: u64, session: &Session) {
        if matches!(session.caller, CallerKind::Ui(_)) && session.client_pid != 0 {
            self.conns().insert(conn_id, session.client_pid);
            self.telemetry
                .track(session.client_pid, telemetry::APP_ROLE);
        }
    }

    fn closed(&self, conn_id: u64) {
        let mut conns = self.conns();
        if let Some(pid) = conns.remove(&conn_id)
            && !conns.values().any(|p| *p == pid)
        {
            self.telemetry.untrack_if(pid, telemetry::APP_ROLE);
        }
    }
}

/// What the shutdown supervisor owns.
struct Supervised {
    lifecycle: Arc<Lifecycle>,
    state: Arc<StateRegistry>,
    hub: Arc<WorkspaceHub>,
    stop: CancellationToken,
    serving: JoinHandle<io::Result<()>>,
    helpers: Vec<JoinHandle<()>>,
    telemetry: Arc<Telemetry>,
    session_end: Option<Arc<SessionEndWatcher>>,
    /// Stopped once the pipe is closed; keep-awake releases its request then.
    desktop_tasks: (Arc<AutoPause>, Arc<KeepAwake>),
}

/// Waits for a drain (or for the listener to fail, which is fatal), then shuts down in the
/// order of [`RunningCore`]'s docs.
async fn supervise(s: Supervised) -> ShutdownReport {
    let Supervised {
        lifecycle,
        state,
        hub,
        stop,
        mut serving,
        helpers,
        telemetry,
        session_end,
        desktop_tasks,
    } = s;
    let drain = lifecycle.drain_token();
    let served_early = tokio::select! {
        () = drain.cancelled() => None,
        served = &mut serving => Some(served),
    };
    if let Some(served) = &served_early {
        let why = match served {
            Ok(Ok(())) => "the pipe listener stopped".to_string(),
            Ok(Err(e)) => format!("the pipe listener failed: {e}"),
            Err(e) => format!("the pipe listener ended: {e}"),
        };
        tracing::error!(why, "fatal error; the core stops");
        lifecycle.begin_drain(DrainReason::Fatal(why));
    }
    let mut report = lifecycle.run_shutdown().await;

    // Sampling stops and telemetry.db is flushed; it is disposable, so nothing waits on it.
    telemetry.shutdown().await;

    // The open workspaces close before the state databases (module docs). It is part of the
    // state step, so the report's steps stay as plan 2 named them.
    hub.close_all().await;

    // The state databases close before the pipe is released (module docs).
    let closing = state.clone();
    if let Err(e) = tokio::task::spawn_blocking(move || closing.close()).await {
        tracing::error!(error = %e, "closing the state databases failed");
    }
    report.steps.push("state.close");

    stop.cancel();
    if served_early.is_none() {
        match serving.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::warn!(error = %e, "the pipe listener failed while stopping"),
            Err(e) => tracing::warn!(error = %e, "the pipe listener ended while stopping"),
        }
    }
    report.steps.push("pipe.close");

    for helper in helpers {
        helper.abort();
    }
    drop(desktop_tasks);
    if let Some(window) = session_end {
        window.shutdown_complete();
    }
    tracing::info!(
        reason = %report.reason,
        steps = ?report.steps,
        abandoned_calls = report.abandoned_calls,
        exit_code = report.exit_code(),
        "core stopped"
    );
    report
}

/// `suite.toml` for a reader of `section` at start: `None` for no file, and for a file that
/// can't be read or doesn't parse, which is logged (QA1 M11: a malformed file never turns a
/// setting off silently; the engine supervisor logs its own `[engines.comfyui]` the same way).
/// The owned engine's output folder for the inbox (P4b-R32): none until the engines exist,
/// for an attached engine or none, and while the owned one isn't ready.
struct EnginesOutput(EnginesSlot);

impl EngineOutput for EnginesOutput {
    fn owned_output(&self) -> Option<std::path::PathBuf> {
        let engines = self.0.get()?;
        let status = engines.comfy().status();
        if status.class != EngineClass::Owned || status.state != EngineState::Ready {
            return None;
        }
        let config = engines.comfy_config()?;
        let root = config.root.as_ref()?;
        Some(comfy_output_folder(root, &config.extra_args))
    }
}

impl crate::tools::OutputFolder for EnginesOutput {
    fn owned_output(&self) -> Option<std::path::PathBuf> {
        EngineOutput::owned_output(self)
    }
}

/// The folder an owned ComfyUI at `root` started with `extra_args` saves its outputs in: the
/// last `--output-directory <dir>`, else `<dir>\output` of the last `--base-directory <dir>`,
/// else `<root>\output`. Each flag is read in its `--flag value` and `--flag=value` forms (as
/// ComfyUI's argparse takes them, the last one wins); a relative `<dir>` is under `root`.
fn comfy_output_folder(root: &std::path::Path, extra_args: &[String]) -> std::path::PathBuf {
    let last = |flag: &str| {
        let mut found = None;
        let mut args = extra_args.iter();
        while let Some(arg) = args.next() {
            if arg == flag {
                found = args.next().cloned().or(found);
            } else if let Some(value) = arg
                .strip_prefix(flag)
                .and_then(|rest| rest.strip_prefix('='))
            {
                found = Some(value.to_string());
            }
        }
        found.map(|dir| root.join(dir))
    };
    last("--output-directory")
        .or_else(|| last("--base-directory").map(|base| base.join("output")))
        .unwrap_or_else(|| root.join("output"))
}

/// `suite.toml`'s `[engines.comfyui] watch_output` (default on), read at core start; a file
/// that can't be read or parsed leaves it on (the engines report the error).
fn watch_output(env: &Env) -> bool {
    env.read_suite_toml()
        .ok()
        .and_then(|text| ComfyConfig::from_suite_toml(&text).ok().flatten())
        .is_none_or(|c| c.watch_output)
}

fn read_suite_toml(env: &Env, section: &str) -> Option<lil_schema::SuiteToml> {
    let path = env.suite_toml_to_read();
    let text = match env.read_suite_toml() {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, section, "suite.toml can't be read; the section's defaults apply");
            return None;
        }
    };
    match lil_schema::SuiteToml::parse(&text) {
        Ok(suite) => Some(suite),
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, section, "suite.toml doesn't parse; the section's defaults apply");
            None
        }
    }
}

/// The folder of the core executable, where installed apps' `apps\` folder is (APP-061).
fn core_dir() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_default()
}

/// `[jobs] preempt_agent_batches` of `suite.toml` (CORE-125): `false` for no file, a file that
/// doesn't parse (logged), or no such key. Read once, at start.
fn preempt_agent_batches(env: &Env) -> bool {
    read_suite_toml(env, "[jobs]").is_some_and(|suite| suite.preempt_agent_batches())
}

/// `[thumbnails] cache_cap_mib` of `suite.toml` (APP-038): `None` (the default cap) for no
/// file, a file that doesn't parse (logged), or no such whole number. Read once, at start.
fn thumbnail_cache_cap_mib(env: &Env) -> Option<u64> {
    read_suite_toml(env, "[thumbnails]").and_then(|suite| suite.thumbnail_cache_cap_mib())
}

/// The `[power]` settings of `suite.toml` (CORE-064); the defaults where there are none.
fn power_settings(env: &Env) -> PowerSettings {
    read_suite_toml(env, "[power]").map_or_else(PowerSettings::default, |suite| {
        PowerSettings::from_toml(&suite.power())
    })
}

/// Starts the hardware telemetry (CORE-059): this machine's hardware sampled once a second, or,
/// on a test channel, the fake hardware script `LIL_TEST_FAKE_HW` names (none: no hardware at
/// all) advanced only by `test.hw_tick`. A test never reads real hardware counters (QA-038).
async fn start_telemetry(cfg: &CoreConfig, events: &Arc<EventBus>) -> Arc<Telemetry> {
    let (env, clock, events) = (cfg.env.clone(), cfg.clock.clone(), events.clone());
    let (test, fake) = (cfg.test_tools, cfg.fake_hw.clone());
    // The sources block (NVML, DXGI, PDH), and so does opening `telemetry.db`.
    tokio::task::spawn_blocking(move || {
        let (src, mode) = if test {
            let fake = fake.and_then(|path| match lil_platform::hw_fake::sources_from_file(&path) {
                Ok(sources) => Some(HwSources::from_fake(sources)),
                Err(e) => {
                    tracing::error!(path = %path.display(), error = %e, "the fake hardware script can't be read; the core samples no hardware");
                    None
                }
            });
            (fake.unwrap_or_else(HwSources::none), TickMode::Manual)
        } else {
            (HwSources::real(), TickMode::Real)
        };
        let telemetry = Telemetry::start(
            src,
            env.local_dir().join("telemetry.db"),
            clock,
            power_settings(&env),
            events,
            mode,
        );
        if mode == TickMode::Real {
            telemetry.set_gpu_opener(Box::new(lil_platform::hw::nvml_gpu));
        }
        telemetry
    })
    .await
    .expect("starting the telemetry does not panic")
}

/// Opens the suite `state.db` and maps its failures to the core's exit codes (5, 6, 7 or 2),
/// logging each with the path.
/// Test channels only ([`crate::config::ENV_TEST_START_GATE`]): its pipe claimed and its suite
/// `state.db` not yet opened, the core makes `<gate>.reached` and waits until `<gate>` exists,
/// so a test holds a core mid-start. Elsewhere nothing.
async fn test_start_gate(env: &Env) {
    if !matches!(env.channel(), lil_platform::Channel::Test(_)) {
        return;
    }
    let Some(gate) = std::env::var_os(crate::config::ENV_TEST_START_GATE).filter(|g| !g.is_empty())
    else {
        return;
    };
    let gate = std::path::PathBuf::from(gate);
    let mut reached = gate.clone().into_os_string();
    reached.push(".reached");
    let _ = crate::store::fsops::write_new_file(
        &std::path::PathBuf::from(reached),
        "start-gate.tmp",
        b"",
        &crate::store::FailPoints::none(),
    );
    while !gate.exists() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn open_suite_state(env: &Env, on_fatal: OnFatal) -> Result<StateRegistry, CoreExit> {
    let path = env.suite_state_db();
    StateRegistry::open(env, on_fatal).map_err(|e| match e {
        StateError::TooNew { found, known } => {
            tracing::error!(
                path = %path.display(),
                found,
                known,
                "the suite state.db is from a newer version of LILITH; nothing was changed"
            );
            CoreExit::StateTooNew(path)
        }
        StateError::Corrupt(why) => {
            tracing::error!(
                path = %path.display(),
                why,
                "the suite state.db is damaged; nothing was changed"
            );
            CoreExit::StateDamaged(path)
        }
        StateError::HotJournal => {
            tracing::error!(
                path = %path.display(),
                "the suite state.db has a hot rollback journal (a crash mid-write); nothing was changed"
            );
            CoreExit::StateHotJournal(path)
        }
        other => {
            tracing::error!(path = %path.display(), error = %other, "cannot open the suite state.db");
            CoreExit::Startup(format!(
                "cannot open the state database {}: {other}",
                path.display()
            ))
        }
    })
}

/// Ticks the idle check (ARCH-020) every [`IDLE_TICK`], or every `idle_after` when a test
/// channel set that shorter (at least once a second), until the core is idle long enough.
async fn tick_idle(lifecycle: Arc<Lifecycle>, idle_after: Duration) {
    let every = IDLE_TICK.min(idle_after.max(Duration::from_secs(1)));
    loop {
        tokio::time::sleep(every).await;
        if lifecycle.is_draining() {
            return;
        }
        if lifecycle.drain_if_idle() {
            return;
        }
    }
}

/// Marks expired confirmations every second ([`Confirm::sweep`]) until the core stops.
async fn sweep_confirmations(confirm: Arc<Confirm>) {
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        confirm.sweep().await;
    }
}

/// The session-end window's messages: a query is only logged (another application can
/// still cancel the logoff); the end of the session begins the drain.
async fn watch_session_end(
    mut messages: tokio::sync::mpsc::UnboundedReceiver<SessionEnd>,
    lifecycle: Arc<Lifecycle>,
) {
    while let Some(msg) = messages.recv().await {
        match msg {
            SessionEnd::QueryEnd => tracing::info!("the Windows session may end"),
            SessionEnd::CloseIgnored => {
                tracing::warn!("the session-end window was sent WM_CLOSE from outside; ignored");
            }
            SessionEnd::End => {
                tracing::info!("the Windows session ends");
                lifecycle.begin_drain(DrainReason::SessionEnd);
            }
        }
    }
}

/// The session-end window's sleep broadcasts, for the desktop's sleep log (ARCH-127).
async fn watch_power(
    mut events: tokio::sync::mpsc::UnboundedReceiver<PowerEvent>,
    watch: Arc<DesktopWatch>,
) {
    while let Some(event) = events.recv().await {
        watch.power_event(event);
    }
}

/// Test channels: drains the core once the test process `pid` is gone, so a test core never
/// outlives its test. A parent that is not running (`NotFound`) is gone. One that cannot be
/// watched (opening it fails otherwise, for example access denied, or the wait cannot be
/// registered) is a fatal error: the core would otherwise outlive its test unseen. `fault`
/// (in-process tests, [`CoreConfig::parent_watch_fault`]) runs before each step, and its `Err`
/// is that step's.
async fn watch_test_parent(pid: u32, lifecycle: Arc<Lifecycle>, fault: Option<ParentWatchFault>) {
    let fault = |step| fault.as_ref().map_or(Ok(()), |f| f(step));
    let cannot_watch = |e: &io::Error| {
        tracing::error!(pid, error = %e, "cannot watch the test parent; the core stops");
        lifecycle.begin_drain(DrainReason::Fatal(format!(
            "cannot watch the test parent {pid}: {e}"
        )));
    };
    match fault(ParentWatchStep::Open).and_then(|()| process::open(pid)) {
        Ok(parent) => {
            let waited = match fault(ParentWatchStep::Wait) {
                Ok(()) => parent.wait().await.map(drop),
                Err(e) => Err(e),
            };
            if let Err(e) = waited {
                cannot_watch(&e);
                return;
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            tracing::info!(pid, error = %e, "the test parent is not running");
        }
        Err(e) => {
            cannot_watch(&e);
            return;
        }
    }
    tracing::info!(pid, "the test parent is gone; stopping");
    lifecycle.begin_drain(DrainReason::TestParentGone);
}

/// A core on its own multi-thread runtime, for in-process tests. Dropping it stops the core
/// (as a test whose parent is gone: running calls get at most `FATAL_BUDGET`).
#[derive(Debug)]
pub struct CoreThread {
    core: Option<RunningCore>,
    rt: Option<tokio::runtime::Runtime>,
}

impl CoreThread {
    pub fn core(&self) -> &RunningCore {
        self.core.as_ref().expect("the core runs until drop")
    }

    /// Waits up to `within` for the core to shut down by itself (a drain something else
    /// began) and returns its report; `None` if it still runs then (the core is then stopped
    /// as on drop). `within` is a failure deadline, never a measurement.
    ///
    /// # Panics
    /// If called inside a tokio runtime.
    pub fn wait_stopped(mut self, within: Duration) -> Option<ShutdownReport> {
        let (core, rt) = (self.core.take()?, self.rt.take()?);
        let lifecycle = core.lifecycle().clone();
        let report = rt.block_on(async {
            let mut shutdown = std::pin::pin!(core.wait());
            match tokio::time::timeout(within, &mut shutdown).await {
                Ok(report) => Some(report),
                Err(_) => {
                    lifecycle.begin_drain(DrainReason::TestParentGone);
                    let _ = tokio::time::timeout(STOP_WAIT, shutdown).await;
                    None
                }
            }
        });
        rt.shutdown_timeout(STOP_WAIT);
        report
    }
}

impl Drop for CoreThread {
    fn drop(&mut self) {
        let (Some(core), Some(rt)) = (self.core.take(), self.rt.take()) else {
            return;
        };
        core.lifecycle().begin_drain(DrainReason::TestParentGone);
        if tokio::runtime::Handle::try_current().is_ok() {
            // Inside another runtime blocking is not allowed; let it wind down by itself.
            rt.shutdown_background();
            return;
        }
        let _ = rt.block_on(async { tokio::time::timeout(STOP_WAIT, core.wait()).await });
        rt.shutdown_timeout(STOP_WAIT);
    }
}

/// How long dropping a [`CoreThread`] waits for its core to stop: past `FATAL_BUDGET`.
const STOP_WAIT: Duration = Duration::from_secs(10);

/// Starts a core on a new multi-thread runtime owned by the returned [`CoreThread`].
///
/// # Panics
/// If the runtime cannot be built or the core cannot start; call it outside any runtime.
pub fn start_in_thread(cfg: CoreConfig) -> CoreThread {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("cannot build the core's runtime");
    let core = rt
        .block_on(start(cfg))
        .unwrap_or_else(|e| panic!("the core did not start: {e}"));
    CoreThread {
        core: Some(core),
        rt: Some(rt),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::path::{Path, PathBuf};

    const ROOT: &str = r"C:\ws";
    const FOLDER: &str = "projects/sketchbook/assets/chr_paper_crane";

    /// A fake `canonicalize`: everything under `C:\ws` exists as written, except what `missing`
    /// names; `denied` can't be resolved; `link` leads to `target`.
    fn fake<'a>(
        missing: &'a [&'a str],
        denied: &'a [&'a str],
        link: Option<(&'a str, &'a str)>,
    ) -> impl Fn(&Path) -> io::Result<PathBuf> + 'a {
        move |at: &Path| {
            let text = at.to_string_lossy().to_lowercase();
            if denied.iter().any(|d| text == d.to_lowercase()) {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }
            if missing.iter().any(|m| text.starts_with(&m.to_lowercase())) {
                return Err(io::Error::from(io::ErrorKind::NotFound));
            }
            if let Some((from, to)) = link
                && text.starts_with(&from.to_lowercase())
            {
                let rest = &at.to_string_lossy()[from.len()..];
                return Ok(PathBuf::from(format!("{to}{rest}")));
            }
            Ok(at.to_path_buf())
        }
    }

    #[test] // spec: CORE-157
    fn a_hold_counts_by_its_plain_or_its_final_path() {
        let root = Path::new(ROOT);
        let none = fake(&[], &[], None);
        assert!(hold_uses_folder(
            root,
            FOLDER,
            &format!("{FOLDER}/work/a.lil"),
            &none
        ));
        assert!(!hold_uses_folder(
            root,
            FOLDER,
            "projects/sketchbook/assets/other/a.lil",
            &none
        ));
        assert!(!hold_uses_folder(
            root,
            FOLDER,
            &format!("{FOLDER}_2/a.lil"),
            &none
        ));
        // A junction inside the folder that leads outside the workspace: the final path is
        // elsewhere, the plain path is inside (re-review N-1).
        let ext = format!(r"{ROOT}\projects\sketchbook\assets\chr_paper_crane\work\ext");
        let out = fake(&[], &[], Some((&ext, r"D:\docs")));
        assert!(hold_uses_folder(
            root,
            FOLDER,
            &format!("{FOLDER}/work/ext/doc.lil"),
            &out
        ));
        assert!(hold_uses_folder(
            root,
            FOLDER,
            &format!(r"{ext}\doc.lil"),
            &out
        ));
        // A junction from outside into the folder counts by its final path.
        let target = format!(r"{ROOT}\{}", FOLDER.replace('/', "\\"));
        let into = fake(&[], &[], Some((r"D:\alias", &target)));
        assert!(hold_uses_folder(root, FOLDER, r"D:\alias\doc.lil", &into));
        // A hold on a path where nothing exists: not this workspace's.
        let gone = fake(&[r"Q:\"], &[], None);
        assert!(!hold_uses_folder(root, FOLDER, r"Q:\nowhere\a.lil", &gone));
    }

    #[test] // spec: CORE-157
    fn a_hold_with_a_colon_in_a_part_counts_as_a_use_before_any_lookup() {
        let root = Path::new(ROOT);
        let never = |at: &Path| -> io::Result<PathBuf> {
            panic!(
                "{}: nothing is looked up for a hold with a colon",
                at.display()
            )
        };
        for hold in [
            r"projects\p\assets\a\Z:\x.lil",
            "projects/p/assets/a/Z:/x.lil",
            r"x\Z:x.lil",
            r"C:\ws\a.lil:stream",
            r"\\?\C:\ws\Z:\x.lil",
            "Z:x.lil",
        ] {
            assert_eq!(lexical(root, hold), None, "{hold}");
            for folder in [FOLDER, "projects/other/assets/chr_other"] {
                assert!(
                    hold_uses_folder(root, folder, hold, &never),
                    "{hold} for {folder}"
                );
            }
        }
        // A drive path's own colon is no part's, also after `\\?\`: it is looked up as before,
        // so it counts for its own folder and not for another asset's.
        let none = fake(&[], &[], None);
        assert!(hold_uses_folder(
            root,
            FOLDER,
            &format!(r"\\?\C:\ws\{}\a.lil", FOLDER.replace('/', "\\")),
            &none
        ));
        assert!(!hold_uses_folder(
            root,
            FOLDER,
            r"\\?\C:\ws\projects\sketchbook\assets\chr_other\a.lil",
            &none
        ));
        // A `..` above the head is still free, as before.
        assert_eq!(lexical(root, r"..\..\x.lil"), None);
        assert!(!hold_uses_folder(root, FOLDER, r"..\..\x.lil", &none));
    }

    #[test] // spec: CORE-157
    fn a_hold_that_cant_be_resolved_counts_as_a_use() {
        let root = Path::new(ROOT);
        // The workspace root can't be resolved: every hold counts.
        let root_denied = fake(&[], &[ROOT], None);
        assert!(hold_uses_folder(
            root,
            FOLDER,
            r"D:\elsewhere\a.lil",
            &root_denied
        ));
        // Resolution stops partway (a folder on the way can't be resolved): it counts.
        let partway = fake(&[r"D:\docs\deep"], &[r"D:\docs"], None);
        assert!(hold_uses_folder(
            root,
            FOLDER,
            r"D:\docs\deep\a.lil",
            &partway
        ));
    }

    #[test] // spec: CORE-179
    fn no_output_folder_until_the_engines_slot_is_filled() {
        assert_eq!(EnginesOutput(EnginesSlot::default()).owned_output(), None);
    }

    #[test] // spec: CORE-179
    fn the_output_folder_is_the_one_comfyui_saves_in() {
        let root = std::path::Path::new(r"C:\comfy");
        let args = |a: &[&str]| a.iter().map(ToString::to_string).collect::<Vec<_>>();
        let folder = |a: &[&str]| comfy_output_folder(root, &args(a));
        assert_eq!(folder(&[]), root.join("output"));
        assert_eq!(folder(&["--lowvram"]), root.join("output"));
        // `--output-directory` in both forms; a relative one is under the root.
        assert_eq!(
            folder(&["--output-directory", r"D:\renders"]),
            std::path::Path::new(r"D:\renders")
        );
        assert_eq!(
            folder(&[r"--output-directory=D:\renders"]),
            std::path::Path::new(r"D:\renders")
        );
        assert_eq!(folder(&["--output-directory", "out"]), root.join("out"));
        // `--base-directory` gives its `output`, in both forms.
        assert_eq!(
            folder(&["--base-directory", r"E:\base"]),
            std::path::Path::new(r"E:\base\output")
        );
        assert_eq!(
            folder(&[r"--base-directory=E:\base"]),
            std::path::Path::new(r"E:\base\output")
        );
        // `--output-directory` wins over `--base-directory`, and the last of a flag wins.
        assert_eq!(
            folder(&["--output-directory=a", "--base-directory", "b"]),
            root.join("a")
        );
        assert_eq!(
            folder(&["--output-directory", "a", "--output-directory=c"]),
            root.join("c")
        );
        // A flag with no value after it, or another flag's name, names nothing.
        assert_eq!(folder(&["--output-directory"]), root.join("output"));
        assert_eq!(folder(&["--output-directoryx=a"]), root.join("output"));
    }
}
