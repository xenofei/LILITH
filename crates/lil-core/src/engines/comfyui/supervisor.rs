//! The ComfyUI supervisor (the module docs of [`crate::engines`]): one owned process tree or one
//! attached engine, the cached engine processes, the idle free and the shutdown stop.
//!
//! **Locks.** `ops` (async) serialises start, stop and restart and holds the owned engine; the
//! supervisor pass only `try_lock`s it, never across a request, so a start in progress owns the
//! engine's state until it ends and nothing waits behind a slow engine. `view`, `pids` and
//! `idle` are plain mutexes held only to copy or set a value, never across an await; `pids` is
//! also held while the telemetry's tracking is updated (the telemetry takes only its own lock),
//! so [`Comfy::pids`] (read under the jobs queue's lock) never waits for slow work.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use lil_platform::engine_spawn::{EngineSpawn, OnLine, pid_listening_on, spawn_engine};
use lil_platform::job_object::{KillOnCloseJob, descendants};
use lil_platform::path_text::Profile;
use lil_platform::process::ProcessHandle;
use lil_platform::sockets::SocketTable;
use lil_platform::{Clock, Env};
use lil_protocol::{ErrorBody, codes};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::client::{ComfyClient, ComfyError};
use super::handler::{SuitePrompts, output_tail_detail};
use super::inventory::{Inventory, argv_of};
use super::outside::{OutsideWatch, Suite};
use super::uploads::Uploads;
use crate::engines::config::{ComfyConfig, DEFAULT_PORT, LOOPBACK};
use crate::engines::{
    COMFYUI_ROLE, Catalogue, EngineClass, EngineState, EngineStatus, InventoryStatus,
    LaunchProfileStatus, Listen, OutsideJobs, TOPIC,
};
use crate::events::{CORE_PROCESS, DiagnosticsSink, EventBus, Op, PlaceComponent};
use crate::jobs::{EngineKind, Jobs};
use crate::meter::UsageSink;
use crate::state::StateDb;
use crate::telemetry::{EngineState as TelemetryEngine, Telemetry};

/// How long after a failed catalogue probe another may be made (plan 4a ruling, 2026-10-24).
const CATALOGUE_RETRY_AFTER: Duration = Duration::from_secs(30);
/// The most catalogue probes of one readiness epoch.
const CATALOGUE_PROBES: u32 = 5;
/// How often the supervisor sweeps the unused uploads.
const SWEEP_EVERY: Duration = Duration::from_secs(60);
/// How often the supervisor asks `/system_stats`.
const MONITOR_EVERY: Duration = Duration::from_secs(1);
/// How often a start asks whether the engine answers yet.
const READY_POLL: Duration = Duration::from_millis(100);
/// How long an owned engine may take to answer after it was started.
/// A first start after a node install may pip-install requirements (ruling P3-R20).
const START_TIMEOUT: Duration = Duration::from_secs(600);
/// The socket checks (an owned engine's loopback re-check, an attached engine's processes and
/// listeners) run on every this many supervisor passes, and on a change of class.
const SOCKET_CHECK_EVERY: u64 = 5;
/// An attached ComfyUI that hasn't answered for this long (the core's clock) was stopped or
/// restarted by whoever runs it: a node install no longer needs a restart.
const RESTART_CLEARS_AFTER: Duration = Duration::from_secs(30);
/// How long a stop waits for the engine's processes to be gone.
const STOP_TIMEOUT: Duration = Duration::from_secs(10);
/// The output lines a failed start shows.
const OUTPUT_TAIL: usize = 40;
/// The last lines of an owned engine's error output its exit keeps, paths removed, for the
/// `engine_exited` detector's finding (QA-109).
pub const ERROR_TAIL: usize = 20;

/// How long an exit waits for the output readers to reach the end of the pipes before it takes
/// the error output's tail.
const OUTPUT_DRAIN: Duration = Duration::from_secs(1);
/// How long the scheduler's unload (`/free`) may take: it waits for the unload before an
/// oversized job starts, so one that never ends must not hold that job forever.
pub const UNLOAD_TIMEOUT: Duration = Duration::from_secs(5);

/// The `tracing` target of the engine's output lines (ARCH-119).
pub const LOG_TARGET: &str = "engine.comfyui";

/// Where a job reaches the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComfyEndpoint {
    pub url: String,
    /// The launcher of an owned engine, the listener of an attached one.
    pub pid: Option<u32>,
    pub class: EngineClass,
    /// `[engines.comfyui] root`, when it is set: the ComfyUI-side cleanup needs it.
    pub root: Option<PathBuf>,
}

/// The kinds of event the supervisor publishes on [`TOPIC`].
#[derive(Debug, Clone, Copy)]
enum Announce {
    Status,
    OutsideJob,
    RestartNeeded,
}

/// An engine the core started.
struct Owned {
    job: KillOnCloseJob,
    launcher: ProcessHandle,
    /// Closed once both output readers have ended (the pipes' end of file): an exit's error
    /// lines are all in the tail by then ([`OUTPUT_DRAIN`]).
    output_done: tokio::sync::watch::Receiver<()>,
}

impl Owned {
    fn running(&self) -> bool {
        matches!(self.launcher.exit_code(), Ok(None))
    }
}

/// What `engines.status` shows, but the parts that come from elsewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
struct View {
    class: EngineClass,
    state: EngineState,
    pid: Option<u32>,
    listen: Listen,
    version: Option<String>,
}

const STOPPED: View = View {
    class: EngineClass::None,
    state: EngineState::Stopped,
    pid: None,
    listen: Listen::Unknown,
    version: None,
};

/// What the supervisor saw of an attached engine, for `restart_needed`: the last listener it
/// found, and since when (the core's clock) the engine hasn't answered.
#[derive(Debug, Clone, Copy, Default)]
struct AttachedSeen {
    listener: Option<u32>,
    unreachable_since: Option<Duration>,
}

/// An engine that went when the suite didn't stop it (QA-109; the `engine_exited` detector
/// reads the newest).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineExit {
    /// Counts the exits of this core run from 1: a newer exit has a higher one.
    pub seq: u64,
    pub how: ExitKind,
}

/// How an engine went ([`EngineExit`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExitKind {
    /// An owned engine's process exited: its exit code (when it could be read) and the last
    /// [`ERROR_TAIL`] lines of its error output, paths removed ([`without_paths`]).
    Owned {
        code: Option<u32>,
        lines: Vec<String>,
    },
    /// An attached engine that had answered stopped answering for [`RESTART_CLEARS_AFTER`].
    Attached,
}

/// When a suite job last used the engine, and whether it was freed since.
#[derive(Debug, Clone, Copy)]
struct Idle {
    last_used: Duration,
    freed: bool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The ComfyUI supervisor (module docs).
pub(crate) struct Comfy {
    config: Option<ComfyConfig>,
    /// Why `[engines.comfyui]` was not read, when it wasn't.
    config_error: Option<String>,
    client: Option<ComfyClient>,
    /// Weak: the jobs hold the GPU scheduler, which holds the engines.
    jobs: Weak<Jobs>,
    telemetry: Arc<Telemetry>,
    events: Arc<EventBus>,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) usage: Arc<dyn UsageSink>,
    /// Supervisor passes so far.
    passes: AtomicU64,
    /// Held for a whole pass: passes (the supervisor's, a test's) run one at a time. Not
    /// `ops`, so a start, stop or `StopEngines` never waits for a pass.
    pass_gate: tokio::sync::Mutex<()>,
    attached: Mutex<AttachedSeen>,
    sockets: Arc<dyn SocketTable>,
    view: Mutex<View>,
    pids: Mutex<Vec<u32>>,
    /// The engine session the telemetry's idle level counts from ([`FitSession`]).
    fit_session: Mutex<FitSession>,
    restart_needed: AtomicBool,
    ops: tokio::sync::Mutex<Option<Owned>>,
    idle: Mutex<Idle>,
    output: Arc<Mutex<VecDeque<String>>>,
    /// The last [`ERROR_TAIL`] lines of the owned engine's error output, paths removed.
    errors: Arc<Mutex<VecDeque<String>>>,
    /// The newest exit the suite didn't cause ([`EngineExit`]).
    exit: Mutex<Option<EngineExit>>,
    /// Cancelled by the `StopEngines` step: the supervisor task ends, a start gives up.
    stopped: CancellationToken,
    /// Cancelled (and replaced) by `stop` and `restart`: every start begun before gives up,
    /// so neither waits behind a start that hangs for its 600 s. A child of `stopped`.
    start_cancel: Mutex<CancellationToken>,
    /// The suite `state.db`: the client id, the uploads.
    suite: Arc<StateDb>,
    /// `Env::local_dir()`: the job caches of jobs without a workspace.
    local_dir: PathBuf,
    /// The suite's prompts in ComfyUI now.
    prompts: Arc<SuitePrompts>,
    /// The channel's `client_id`, read (or minted) once.
    client_id: tokio::sync::OnceCell<String>,
    /// When the unused uploads were last swept (the core's monotonic clock).
    swept: Mutex<Option<Duration>>,
    env: Env,
    /// Outside jobs ([`super::outside`]).
    outside: Arc<OutsideWatch>,
    /// `(readiness epoch, ready)`: the epoch counts the times the engine became ready (0:
    /// never), so what was learnt of one engine run ([`GraphInfo`], the inventory) is dropped
    /// with it.
    ready: tokio::sync::watch::Sender<(u64, bool)>,
    /// `/object_info` and `/node_replacements`, read once per readiness epoch.
    graph_info: tokio::sync::Mutex<Option<(u64, Arc<GraphInfo>)>>,
    /// The model inventory refreshed in a readiness epoch.
    inventory: Mutex<Option<(u64, Arc<Inventory>)>>,
    /// The newest inventory of this core run, whatever its epoch (`models.report`).
    last_inventory: Mutex<Option<Arc<Inventory>>>,
    /// The newest environment capture of this core run (the inventory job's), which the
    /// environment record shares ([`super::environment::record_part`]).
    capture: Mutex<Option<Arc<Value>>>,
    /// The newest capture the suite `state.db` keeps, read once per core run, and the model
    /// files and hashes it keeps, read once per core run when a graph first asks
    /// ([`super::environment::record_part`]).
    stored_capture: tokio::sync::OnceCell<Option<Value>>,
    stored_files: tokio::sync::OnceCell<Arc<Vec<super::inventory::ModelFile>>>,
    /// The asset catalogue as probed in a readiness epoch (ARCH-065).
    catalogue: Mutex<Option<CatalogueProbe>>,
    /// The command line of the engine that answered last (`system_stats.system.argv`), kept
    /// after it stopped ([`Comfy::model_args`]).
    argv: Mutex<Option<Vec<String>>>,
}

/// One engine session for the fit signal (ARCH-071, P4b-R37 as Appendix H states it): when the
/// engine process (its class and launcher or listener pid) first became ready, and the engine
/// processes last known. It ends only when that process is gone: an owned engine stopped or
/// exited, an attached one unanswering for [`RESTART_CLEARS_AFTER`], or another process
/// ready in its place. A missed status poll (Unreachable, or an attached engine shown stopped
/// for a moment) keeps it, and its processes, so the idle level and a running job's figure go
/// on.
#[derive(Debug, Default)]
struct FitSession {
    ready_at_ms: Option<i64>,
    process: Option<EngineProcess>,
    pids: Vec<u32>,
}

/// An engine process as the fit session knows it: its class and its launcher or listener pid
/// (`None` when the lookup found none).
type EngineProcess = (EngineClass, Option<u32>);

/// Whether an engine ready as `now` starts a new fit session over the session's `current`
/// process, and the process the session then records. Only another known process starts one:
/// another class, or another known pid. A lookup that found no pid keeps the session and the
/// pid it knew, and a first known pid joins the session (a failed listener lookup is no restart).
fn session_process(current: Option<EngineProcess>, now: EngineProcess) -> (bool, EngineProcess) {
    match current {
        Some((class, known)) if class == now.0 => match (known, now.1) {
            (Some(a), Some(b)) if a != b => (true, now),
            _ => (false, (class, now.1.or(known))),
        },
        _ => (true, now),
    }
}

/// The asset-catalogue probes of one readiness epoch.
#[derive(Debug, Clone, Copy)]
struct CatalogueProbe {
    epoch: u64,
    found: Catalogue,
    /// An answer that stands: no more probes this epoch.
    settled: bool,
    attempts: u32,
    /// When the last probe was made (the core's monotonic clock).
    last: Duration,
}

/// What the graph checks need of one engine run: `/object_info` and `/node_replacements`
/// (`{}` for a ComfyUI without that route).
#[derive(Debug)]
pub(crate) struct GraphInfo {
    pub object_info: Arc<Value>,
    pub replacements: Value,
}

impl GraphInfo {
    /// A copy of `graph` as ComfyUI runs it: its node replacements applied for the classes
    /// ComfyUI doesn't have, each only to a class it has, as ComfyUI applies them; with each
    /// `(old, new)` class pair applied, in node order.
    pub(crate) fn replaced(&self, graph: &Value) -> (Value, Vec<(String, String)>) {
        let missing_classes: serde_json::Map<String, Value> = self
            .replacements
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(class, _)| self.object_info.get(class.as_str()).is_none())
            .filter(|(_, entry)| {
                super::graph::replacement_class(entry)
                    .is_some_and(|new| self.object_info.get(new).is_some())
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let mut replaced = graph.clone();
        let applied =
            super::graph::apply_node_replacements(&mut replaced, &Value::Object(missing_classes));
        (replaced, applied)
    }
}

impl Comfy {
    pub(crate) fn new(
        env: &Env,
        jobs: Arc<Jobs>,
        telemetry: Arc<Telemetry>,
        events: Arc<EventBus>,
        clock: Arc<dyn Clock>,
        usage: Arc<dyn UsageSink>,
        sockets: Arc<dyn SocketTable>,
    ) -> Arc<Comfy> {
        let (config, config_error) = match read_config(env) {
            Ok(config) => (config, None),
            Err(why) => {
                tracing::warn!(error = %why, "[engines.comfyui] in suite.toml can't be read; ComfyUI counts as not configured");
                (None, Some(why))
            }
        };
        let client = config
            .as_ref()
            .and_then(|c| ComfyClient::new(&c.url()).ok());
        let now = clock.monotonic();
        let suite = jobs.suite_state();
        let stopped = CancellationToken::new();
        Arc::new(Comfy {
            config,
            config_error,
            client,
            jobs: Arc::downgrade(&jobs),
            telemetry,
            events,
            clock,
            usage,
            passes: AtomicU64::new(0),
            pass_gate: tokio::sync::Mutex::new(()),
            attached: Mutex::default(),
            sockets,
            view: Mutex::new(STOPPED),
            pids: Mutex::new(Vec::new()),
            fit_session: Mutex::default(),
            restart_needed: AtomicBool::new(false),
            ops: tokio::sync::Mutex::new(None),
            idle: Mutex::new(Idle {
                last_used: now,
                freed: false,
            }),
            output: Arc::default(),
            errors: Arc::default(),
            exit: Mutex::new(None),
            start_cancel: Mutex::new(stopped.child_token()),
            stopped,
            suite,
            local_dir: env.local_dir(),
            prompts: Arc::default(),
            client_id: tokio::sync::OnceCell::new(),
            swept: Mutex::new(None),
            env: env.clone(),
            outside: Arc::default(),
            ready: tokio::sync::watch::Sender::new((0, false)),
            graph_info: tokio::sync::Mutex::new(None),
            inventory: Mutex::new(None),
            last_inventory: Mutex::new(None),
            capture: Mutex::new(None),
            stored_capture: tokio::sync::OnceCell::new(),
            stored_files: tokio::sync::OnceCell::new(),
            catalogue: Mutex::new(None),
            argv: Mutex::new(None),
        })
    }

    /// At the core's start: the upload references a dead core left are dropped.
    pub(crate) async fn reset_uploads(&self) {
        Uploads::new(self.suite.clone(), self.clock.clone())
            .reset()
            .await;
    }

    /// Whether the owned engine whose launcher was `pid` has stopped: its prompts went with
    /// it (an attached engine that stops answering may only be busy, so it never counts).
    pub(crate) fn owned_gone(&self, pid: Option<u32>) -> bool {
        let v = lock(&self.view).clone();
        !(v.class == EngineClass::Owned && v.pid == pid) && matches!(v.state, EngineState::Stopped)
    }

    /// The HTTP client, when ComfyUI is configured.
    pub(crate) fn client(&self) -> Option<&ComfyClient> {
        self.client.as_ref()
    }

    pub(crate) fn prompts(&self) -> &Arc<SuitePrompts> {
        &self.prompts
    }

    pub(crate) fn suite_state(&self) -> Arc<StateDb> {
        self.suite.clone()
    }

    pub(crate) fn local_dir(&self) -> &Path {
        &self.local_dir
    }

    /// The client of the `comfy.prompt` jobs: with the channel's stable `client_id`, kept in
    /// the suite `state.db` (`comfy_client`), minted with `mint` the first time.
    ///
    /// # Errors
    /// `engine.not_configured`; `state.unavailable` when the id can't be read or kept.
    pub(crate) async fn prompt_client(
        &self,
        mint: impl FnOnce() -> String,
    ) -> Result<ComfyClient, ErrorBody> {
        let (_, client) = self.configured()?;
        let suite = self.suite.clone();
        let id = self
            .client_id
            .get_or_try_init(|| async move {
                let minted = mint();
                suite
                    .call(move |conn| {
                        let run = || -> rusqlite::Result<String> {
                            let tx = conn.transaction_with_behavior(
                                rusqlite::TransactionBehavior::Immediate,
                            )?;
                            let kept: Option<String> = tx
                                .query_row("SELECT id FROM comfy_client LIMIT 1", [], |r| r.get(0))
                                .map(Some)
                                .or_else(|e| match e {
                                    rusqlite::Error::QueryReturnedNoRows => Ok(None),
                                    e => Err(e),
                                })?;
                            let id = match kept {
                                Some(id) => id,
                                None => {
                                    tx.execute(
                                        "INSERT INTO comfy_client (id) VALUES (?1)",
                                        [&minted],
                                    )?;
                                    minted
                                }
                            };
                            tx.commit()?;
                            Ok(id)
                        };
                        run().map_err(|e| crate::state::StateError::Io(e.to_string()))
                    })
                    .await
                    .map_err(|e| {
                        ErrorBody::new(
                            &codes::STATE_UNAVAILABLE,
                            format!("ComfyUI's client id can't be read or kept: {e}"),
                            "",
                        )
                    })
            })
            .await?;
        Ok(client.clone().with_client_id(id.clone()))
    }

    /// The `CancelEnginePrompts` step: the suite's own prompts get their per-job cancel.
    pub(crate) async fn cancel_prompts(&self) {
        if let Some(client) = &self.client {
            self.prompts.cancel_all(client).await;
        }
    }

    /// Starts the supervisor task (when ComfyUI is configured): a pass now, then one every
    /// second, until the engines are dropped or stopped.
    pub(crate) fn spawn_monitor(this: &Arc<Comfy>) {
        if this.client.is_none() {
            return;
        }
        let weak = Arc::downgrade(this);
        let stopped = this.stopped.clone();
        tokio::spawn(async move {
            loop {
                let Some(comfy) = weak.upgrade() else {
                    return;
                };
                comfy.tick().await;
                drop(comfy);
                tokio::select! {
                    () = stopped.cancelled() => return,
                    () = tokio::time::sleep(MONITOR_EVERY) => {}
                }
            }
        });
    }

    pub(crate) fn config_unread(&self) -> bool {
        self.config_error.is_some()
    }

    pub(crate) fn config(&self) -> Option<&ComfyConfig> {
        self.config.as_ref()
    }

    /// The arguments that say where ComfyUI looks for models ([`mod@super::model_folders`]): a
    /// running engine's own. While none runs, or an owned one starts: those an owned one gets,
    /// when a job would start it; else the last known ones.
    pub(crate) fn model_args(&self) -> Vec<String> {
        let (class, state) = {
            let view = lock(&self.view);
            (view.class, view.state)
        };
        let starts = match class {
            EngineClass::Owned => state == EngineState::Starting,
            EngineClass::Attached => false,
            EngineClass::None => self
                .config
                .as_ref()
                .is_some_and(|c| c.autostart && c.root.is_some()),
        };
        // Of an owned start's arguments only `extra_args` can name model folders.
        let extra = || self.config.as_ref().map(|c| c.extra_args.clone());
        let last = lock(&self.argv).clone().filter(|_| !starts);
        last.or_else(extra).unwrap_or_default()
    }

    /// Keeps the command line of the engine that gave `stats`.
    fn keep_argv(&self, stats: &Value) {
        *lock(&self.argv) = Some(argv_of(stats));
    }

    /// The cached engine processes.
    pub(crate) fn pids(&self) -> Vec<u32> {
        lock(&self.pids).clone()
    }

    fn url(&self) -> String {
        self.config.as_ref().map_or_else(
            || format!("http://{LOOPBACK}:{DEFAULT_PORT}"),
            ComfyConfig::url,
        )
    }

    pub(crate) fn status(&self) -> EngineStatus {
        let v = lock(&self.view).clone();
        EngineStatus {
            engine: EngineKind::ComfyUi,
            class: v.class,
            state: v.state,
            url: self.url(),
            pid: v.pid,
            version: v.version,
            listen: v.listen,
            outside_jobs: OutsideJobs {
                running: self.outside.running(),
                queued: self.outside.queued(),
            },
            suite_job: self.prompts.current(),
            restart_needed: self.restart_needed.load(Ordering::SeqCst),
            models_root_set: self.config.as_ref().is_some_and(|c| c.root.is_some()),
            inventory: self.current_inventory().map(|inv| InventoryStatus {
                models: u32::try_from(inv.files.len()).unwrap_or(u32::MAX),
                refreshed: inv.refreshed.clone(),
            }),
            launch_profile: self
                .config
                .as_ref()
                .filter(|_| v.class != EngineClass::Attached)
                .map(|c| LaunchProfileStatus::of(&c.profile)),
            asset_catalogue: self.catalogue_now(v.state),
        }
    }

    /// The catalogue probed since the engine last became ready; `unknown` before that, or when
    /// it isn't ready.
    fn catalogue_now(&self, state: EngineState) -> Catalogue {
        let epoch = self.ready_epoch();
        match *lock(&self.catalogue) {
            Some(p) if p.epoch == epoch && state == EngineState::Ready => p.found,
            _ => Catalogue::Unknown,
        }
    }

    /// Probes the asset catalogue when the engine becomes ready (ARCH-065; Appendix G), and
    /// again after a probe that didn't settle (anything but an answer or a 404), at least
    /// [`CATALOGUE_RETRY_AFTER`] later and at most [`CATALOGUE_PROBES`] times per readiness
    /// epoch, until an answer stands; publishes the status once it is `on` or `off`. Called by a
    /// supervisor pass that found the engine ready.
    async fn probe_catalogue(&self, client: &ComfyClient) {
        let epoch = self.ready_epoch();
        let now = self.clock.monotonic();
        let before = (*lock(&self.catalogue)).filter(|p| p.epoch == epoch);
        let due = before.is_none_or(|p| {
            !p.settled
                && p.attempts < CATALOGUE_PROBES
                && now.saturating_sub(p.last) >= CATALOGUE_RETRY_AFTER
        });
        if epoch == 0 || !due {
            return;
        }
        let answer = client.asset_catalogue().await;
        let found = answer.unwrap_or(Catalogue::Unknown);
        *lock(&self.catalogue) = Some(CatalogueProbe {
            epoch,
            found,
            settled: answer.is_some(),
            attempts: before.map_or(1, |p| p.attempts + 1),
            last: now,
        });
        tracing::info!(catalogue = ?found, settled = answer.is_some(), "ComfyUI's asset catalogue was probed");
        if found != Catalogue::Unknown {
            self.publish(Announce::Status);
        }
    }

    fn endpoint(&self) -> ComfyEndpoint {
        let v = lock(&self.view).clone();
        ComfyEndpoint {
            url: self.url(),
            pid: v.pid,
            class: v.class,
            root: self.config.as_ref().and_then(|c| c.root.clone()),
        }
    }

    fn publish(&self, kind: Announce) {
        let engine = serde_json::to_value(self.status()).unwrap_or(Value::Null);
        // One literal per kind, so the event registry's scan sees each (PDF-R4).
        let data = match kind {
            Announce::Status => json!({"kind": "status", "engine": engine}),
            Announce::OutsideJob => json!({"kind": "outside_job", "engine": engine}),
            Announce::RestartNeeded => json!({"kind": "restart_needed", "engine": engine}),
        };
        self.events.publish(TOPIC, data);
    }

    /// Sets what `engines.status` shows; a change is published.
    fn set_view(&self, v: View) {
        if self.store_view(v) {
            self.publish(Announce::Status);
        }
    }

    /// Stores `v`; whether it changed. Becoming ready (from another state, or as another class)
    /// starts a new readiness epoch. An owned engine that stopped runs no outside job any more;
    /// an attached one that stops answering may only be busy, so its outside counts clear only
    /// after [`RESTART_CLEARS_AFTER`] of silence (`attached_unreachable`).
    fn store_view(&self, v: View) -> bool {
        let old = {
            let mut view = lock(&self.view);
            std::mem::replace(&mut *view, v.clone())
        };
        let ready = v.state == EngineState::Ready;
        let new_run = ready && (old.state != EngineState::Ready || old.class != v.class);
        self.ready.send_if_modified(|(epoch, was)| {
            let before = (*epoch, *was);
            if new_run {
                *epoch += 1;
            }
            *was = ready;
            before != (*epoch, *was)
        });
        let session = {
            let mut fit = lock(&self.fit_session);
            let before = fit.ready_at_ms;
            if v.state == EngineState::Stopped && old.class == EngineClass::Owned {
                *fit = FitSession::default();
            }
            if ready {
                let (new, process) = session_process(fit.process, (v.class, v.pid));
                if new {
                    fit.ready_at_ms = Some(self.now_ms());
                }
                fit.process = Some(process);
            }
            before != fit.ready_at_ms
        };
        let outside_cleared = v.state == EngineState::Stopped
            && old.class == EngineClass::Owned
            && self.outside.clear();
        if outside_cleared {
            self.publish(Announce::OutsideJob);
        }
        if session || outside_cleared {
            self.push_engine_state();
        }
        old != v
    }

    /// Tells the telemetry the engine's processes, when it became ready and whether an
    /// outside job runs (`engines` uses `telemetry`, never the reverse). The push is made under
    /// the session's lock, so two pushes land in the order their states were read; the telemetry
    /// takes only its own lock and never calls back.
    fn push_engine_state(&self) {
        let outside_busy = self.outside.any();
        let fit = lock(&self.fit_session);
        self.telemetry.set_engine_state(TelemetryEngine {
            engine: COMFYUI_ROLE.to_string(),
            pids: fit.pids.clone(),
            ready_at_ms: fit.ready_at_ms,
            outside_busy,
        });
    }

    /// A suite job's prompt began executing (`execution_start`): the telemetry fixes the job's
    /// idle level for the fit signal and the spill alert (ARCH-071, APP-132).
    pub(crate) fn job_started(&self, job_id: &str) {
        self.telemetry.job_started(job_id, COMFYUI_ROLE);
    }

    /// A suite job's attempt on the engine ended.
    pub(crate) fn job_ended(&self, job_id: &str) {
        self.telemetry.job_ended(job_id);
    }

    /// The readiness epoch now (see the `ready` field).
    pub(crate) fn ready_epoch(&self) -> u64 {
        self.ready.borrow().0
    }

    /// `(readiness epoch, ready)`, as it changes.
    pub(crate) fn ready_rx(&self) -> tokio::sync::watch::Receiver<(u64, bool)> {
        self.ready.subscribe()
    }

    /// Cancelled by the `StopEngines` step.
    pub(crate) fn stopped(&self) -> CancellationToken {
        self.stopped.clone()
    }

    pub(crate) fn outside(&self) -> &Arc<OutsideWatch> {
        &self.outside
    }

    /// The jobs, while the core has them.
    pub(crate) fn jobs(&self) -> Option<Arc<Jobs>> {
        self.jobs.upgrade()
    }

    /// The NVML driver version of the latest GPU reading.
    pub(crate) fn driver(&self) -> Option<String> {
        self.telemetry.snapshot().gpu.map(|g| g.driver)
    }

    /// The GPU adapter's name in the latest reading (a job's `engine_device`).
    pub(crate) fn gpu_name(&self) -> Option<String> {
        self.telemetry.snapshot().gpu.map(|g| g.name)
    }

    /// Now, in seconds since 1970, by the core's clock.
    fn now_secs(&self) -> i64 {
        self.clock
            .utc_now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
    }

    /// Now, in milliseconds since 1970, by the core's clock.
    pub(crate) fn now_ms(&self) -> i64 {
        self.clock
            .utc_now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
    }

    /// The core's route to Diagnostics.
    pub(crate) fn diagnostics_sink(&self) -> DiagnosticsSink {
        self.events.diagnostics_sink()
    }

    /// Now, RFC 3339 UTC, by the core's clock.
    pub(crate) fn now_rfc3339(&self) -> String {
        lil_schema::time::rfc3339(self.now_secs())
    }

    /// The default workspace's folder (its `registry/models.yaml` names model files).
    pub(crate) fn default_workspace(&self) -> Option<PathBuf> {
        crate::workspace::default_of(&self.env).map(|w| w.path)
    }

    /// Keeps the inventory a job refreshed in readiness `epoch`. Unless the engine became ready
    /// again since, it says so on the topic: `status` then carries it. An overtaken one is only
    /// `models.report`'s, and a `status` would carry no inventory to tell it by.
    pub(crate) fn set_inventory(&self, epoch: u64, inventory: Inventory) {
        let inventory = Arc::new(inventory);
        *lock(&self.last_inventory) = Some(inventory.clone());
        if epoch == self.ready_epoch() {
            *lock(&self.inventory) = Some((epoch, inventory));
            self.publish(Announce::Status);
        }
    }

    /// The inventory job kept an environment capture: `engines.environment` has something new,
    /// after the engine's own `ready` event.
    pub(crate) fn capture_kept(&self) {
        self.publish(Announce::Status);
    }

    /// The newest inventory of this core run, even of an engine that has stopped since.
    pub(crate) fn last_inventory(&self) -> Option<Arc<Inventory>> {
        lock(&self.last_inventory).clone()
    }

    /// Keeps the environment capture the inventory job took (an [`super::EnvCapture`] as
    /// JSON), whether or not it was stored: the environment record shares it.
    pub(crate) fn set_capture(&self, capture: Value) {
        *lock(&self.capture) = Some(Arc::new(capture));
    }

    /// The newest environment capture of this core run, if one was taken.
    pub(crate) fn capture(&self) -> Option<Arc<Value>> {
        lock(&self.capture).clone()
    }

    /// The newest capture the suite `state.db` keeps, read once per core run.
    pub(crate) fn stored_capture(&self) -> &tokio::sync::OnceCell<Option<Value>> {
        &self.stored_capture
    }

    /// The model files and hashes the suite `state.db` keeps, read once per core run.
    pub(crate) fn stored_files(
        &self,
    ) -> &tokio::sync::OnceCell<Arc<Vec<super::inventory::ModelFile>>> {
        &self.stored_files
    }

    /// The inventory refreshed since the engine last became ready, if any.
    pub(crate) fn current_inventory(&self) -> Option<Arc<Inventory>> {
        let epoch = self.ready_epoch();
        lock(&self.inventory)
            .as_ref()
            .filter(|(e, _)| *e == epoch)
            .map(|(_, inv)| inv.clone())
    }

    /// `/object_info` and `/node_replacements` of this engine run, read once per readiness
    /// epoch. A ComfyUI that doesn't serve `/node_replacements` (404) has none.
    ///
    /// # Errors
    /// [`ComfyError`] of `/object_info` or `/node_replacements`.
    pub(crate) async fn graph_info(
        &self,
        client: &ComfyClient,
    ) -> Result<Arc<GraphInfo>, ComfyError> {
        let epoch = self.ready_epoch();
        let mut cached = self.graph_info.lock().await;
        if let Some((e, info)) = cached.as_ref()
            && *e == epoch
        {
            return Ok(info.clone());
        }
        let object_info = client.object_info().await?;
        let replacements = match client.node_replacements().await {
            Ok(r) => r,
            Err(ComfyError::Http(404, _)) => json!({}),
            Err(e) => return Err(e),
        };
        let info = Arc::new(GraphInfo {
            object_info: Arc::new(object_info),
            replacements,
        });
        *cached = Some((epoch, info.clone()));
        Ok(info)
    }

    /// The [`GraphInfo`] a job's environment record applies to its graph (diagnostics,
    /// QA-110): this readiness epoch's, read now when ComfyUI is ready and it hasn't been
    /// (the prompt's checks then use the same), else the newest this core run read; `None`
    /// before any.
    pub(crate) async fn graph_info_for_record(&self) -> Option<Arc<GraphInfo>> {
        let (_, ready) = *self.ready.borrow();
        if ready
            && let Some(client) = &self.client
            && let Ok(info) = self.graph_info(client).await
        {
            return Some(info);
        }
        self.graph_info
            .lock()
            .await
            .as_ref()
            .map(|(_, info)| info.clone())
    }

    /// A new call id (`c_<16 hex>`) for a usage draft no tool call made.
    fn call_id(&self) -> String {
        self.jobs
            .upgrade()
            .map_or_else(|| "c_0000000000000000".to_string(), |j| j.mint_id("c"))
    }

    /// One poll of outside jobs ([`super::outside`]): the counts (a change is published on the
    /// `engines` topic as `outside_job`) and the usage of paid outside prompts.
    pub(crate) async fn poll_outside(&self) {
        let Some(client) = &self.client else {
            return;
        };
        let jobs = self.jobs.upgrade();
        // Taken once ComfyUI's answers are in.
        let suite = || {
            let mut prompt_ids = self.prompts.prompt_ids();
            if let Some(jobs) = &jobs {
                prompt_ids.extend(jobs.adopted_engine_ids());
            }
            Suite { prompt_ids }
        };
        let open_job = |id: String| {
            let jobs = jobs.clone();
            async move {
                match jobs {
                    Some(jobs) => jobs.is_open_job_engine_id(&id).await,
                    None => false,
                }
            }
        };
        let now = self.now_secs();
        let object_info = || async {
            match self.graph_info(client).await {
                Ok(info) => Some(info.object_info.clone()),
                Err(e) => {
                    tracing::debug!(error = %e, "ComfyUI's object info could not be read for an outside prompt");
                    None
                }
            }
        };
        let mut call_id = || self.call_id();
        let (changed, drafts) = self
            .outside
            .poll(
                client,
                suite,
                open_job,
                &self.suite,
                now,
                object_info,
                &mut call_id,
            )
            .await;
        if changed {
            self.publish(Announce::OutsideJob);
            self.push_engine_state();
        }
        // The open `outside_paid` row is the write-ahead record (ruling P3-R27): the line, then
        // the mark. A core that stops in between finds the line in the log and writes no
        // second one; a line that can't be written leaves the row open for the next core.
        for u in drafts {
            match self
                .usage
                .record_outside(&u.prompt_id, u.draft, u.ctx)
                .await
            {
                Ok(()) => {
                    self.events.diagnostics_sink().passed(
                        &codes::CORE_RECORD_FAILED,
                        PlaceComponent::Process,
                        CORE_PROCESS,
                        Op::of("engines.record_outside_usage"),
                    );
                    if let Err(e) =
                        super::outside::mark_recorded(&self.suite, &u.prompt_id, now).await
                    {
                        tracing::warn!(error = %e, "a paid outside prompt's usage can't be marked recorded");
                    }
                }
                Err(e) => {
                    tracing::error!(code = %e.code, error = %e.message, "a paid outside prompt's usage line could not be written; the next core writes it");
                    let sink = self.events.diagnostics_sink();
                    sink.report(
                        &codes::CORE_RECORD_FAILED,
                        PlaceComponent::Process,
                        CORE_PROCESS, Op::of("engines.record_outside_usage"),
                        &format!("The usage of a paid prompt run outside the suite could not be written down; the next start writes it: {}", e.message),
                        json!({"code": e.code}),
                    );
                }
            }
        }
    }

    /// Replaces the cached engine processes; the telemetry tracks the new ones and forgets the
    /// gone ones. The diff is applied while the cache is locked, so concurrent calls leave the
    /// telemetry and the cache in step (the telemetry takes only its own lock and never calls
    /// back).
    fn set_pids(&self, new: Vec<u32>) {
        let mut pids = lock(&self.pids);
        for pid in pids.iter().filter(|p| !new.contains(p)) {
            self.telemetry.untrack_if(*pid, COMFYUI_ROLE);
        }
        for pid in new.iter().filter(|p| !pids.contains(p)) {
            self.telemetry.track(*pid, COMFYUI_ROLE);
        }
        // The session keeps the last processes known: none listed is a missed poll.
        let changed = {
            let mut fit = lock(&self.fit_session);
            let changed = !new.is_empty() && fit.pids != new;
            if changed {
                fit.pids.clone_from(&new);
            }
            changed
        };
        *pids = new;
        drop(pids);
        if changed {
            self.push_engine_state();
        }
    }

    pub(crate) fn set_restart_needed(&self) {
        self.restart_needed.store(true, Ordering::SeqCst);
        self.publish(Announce::RestartNeeded);
    }

    fn configured(&self) -> Result<(&ComfyConfig, &ComfyClient), ErrorBody> {
        match (&self.config, &self.client) {
            (Some(config), Some(client)) => Ok((config, client)),
            _ => Err(not_configured(match &self.config_error {
                Some(why) => format!("ComfyUI is not configured: {why}"),
                None => "ComfyUI is not configured: suite.toml has no [engines.comfyui] table."
                    .to_string(),
            })),
        }
    }

    /// A suite job uses the engine now: the idle time starts again.
    fn touch(&self) {
        let now = self.clock.monotonic();
        *lock(&self.idle) = Idle {
            last_used: now,
            freed: false,
        };
    }

    /// One supervision pass (module docs of [`crate::engines`]).
    pub(crate) async fn tick(&self) {
        let (Some(config), Some(client)) = (&self.config, &self.client) else {
            return;
        };
        let _pass = self.pass_gate.lock().await;
        // Uploads no job has used for 24 h leave `<root>\input` (CORE-130), looked at once a
        // minute.
        if let Some(root) = &config.root {
            let now = self.clock.monotonic();
            let due = {
                let mut swept = lock(&self.swept);
                let due = swept.is_none_or(|at| now.saturating_sub(at) >= SWEEP_EVERY);
                if due {
                    *swept = Some(now);
                }
                due
            };
            if due {
                Uploads::new(self.suite.clone(), self.clock.clone())
                    .sweep(root)
                    .await;
            }
        }
        let checks = self
            .passes
            .fetch_add(1, Ordering::SeqCst)
            .is_multiple_of(SOCKET_CHECK_EVERY);
        // What the pass needs of the owned engine, copied: `ops` is never held across a
        // request, so a start, stop or `StopEngines` never waits behind a slow engine. A start,
        // stop or restart in progress owns the state, and the pass leaves it alone.
        let owned = {
            let Ok(ops) = self.ops.try_lock() else {
                return;
            };
            ops.as_ref().map(|o| (o.launcher.pid(), o.job.pids().ok()))
        };
        let answer = client.system_stats().await;
        match (owned, answer) {
            (Some((launcher, pids)), Ok(stats)) => {
                if checks
                    && let Some(pids) = &pids
                    && let Err(e) = self.check_still_loopback(pids).await
                {
                    self.stop_exposed(launcher, e).await;
                    return;
                }
                {
                    let Ok(ops) = self.ops.try_lock() else {
                        return;
                    };
                    if ops.as_ref().map(|o| o.launcher.pid()) != Some(launcher) {
                        return;
                    }
                    if let Some(pids) = pids {
                        self.set_pids(pids);
                    }
                    self.keep_argv(&stats);
                    self.set_view(View {
                        class: EngineClass::Owned,
                        state: EngineState::Ready,
                        pid: Some(launcher),
                        listen: Listen::Loopback,
                        version: version_of(&stats),
                    });
                }
                self.probe_catalogue(client).await;
                self.idle_free(config, client).await;
            }
            (Some((launcher, _)), Err(e)) => {
                let Ok(mut ops) = self.ops.try_lock() else {
                    return;
                };
                let Some(owned) = ops.as_ref().filter(|o| o.launcher.pid() == launcher) else {
                    return;
                };
                if owned.running() {
                    if let Ok(pids) = owned.job.pids() {
                        self.set_pids(pids);
                    }
                    let mut v = lock(&self.view).clone();
                    v.state = EngineState::Unreachable;
                    self.set_view(v);
                } else {
                    // The `engine_exited` detector reports it (QA-109): the finding is its
                    // record, with the exit code and the last lines of the error output.
                    let code = owned.launcher.exit_code().ok().flatten();
                    // The error output's last lines are read to the pipes' end first, briefly.
                    let mut done = owned.output_done.clone();
                    let _ = tokio::time::timeout(OUTPUT_DRAIN, done.changed()).await;
                    tracing::info!(error = %e, code, "the owned ComfyUI has exited");
                    let lines = lock(&self.errors).iter().cloned().collect();
                    self.record_exit(ExitKind::Owned { code, lines });
                    if let Some(owned) = ops.take() {
                        end(owned).await;
                    }
                    self.set_pids(Vec::new());
                    self.set_view(STOPPED);
                }
            }
            (None, Ok(stats)) => {
                let known = lock(&self.view).class == EngineClass::Attached;
                let found = if checks || !known {
                    Some(self.discover_attached(config.port).await)
                } else {
                    None
                };
                let Ok(ops) = self.ops.try_lock() else {
                    return;
                };
                if ops.is_some() {
                    return;
                }
                lock(&self.attached).unreachable_since = None;
                match found {
                    Some(found) => self.apply_attached(found, &stats),
                    None => {
                        self.keep_argv(&stats);
                        let mut v = lock(&self.view).clone();
                        v.version = version_of(&stats);
                        self.set_view(v);
                    }
                }
                drop(ops);
                self.probe_catalogue(client).await;
            }
            (None, Err(_)) => {
                let Ok(ops) = self.ops.try_lock() else {
                    return;
                };
                if ops.is_none() {
                    self.set_pids(Vec::new());
                    self.set_view(STOPPED);
                    self.attached_unreachable();
                }
            }
        }
    }

    /// An attached engine that once answered doesn't now: after [`RESTART_CLEARS_AFTER`] of
    /// that, it was stopped or restarted, so `restart_needed` clears. One failed request alone
    /// clears nothing.
    fn attached_unreachable(&self) {
        let now = self.clock.monotonic();
        let gone = {
            let mut seen = lock(&self.attached);
            let since = *seen.unreachable_since.get_or_insert(now);
            let gone = now.saturating_sub(since) >= RESTART_CLEARS_AFTER;
            if gone && seen.listener.is_some() {
                *seen = AttachedSeen::default();
                self.restart_needed.store(false, Ordering::SeqCst);
                self.record_exit(ExitKind::Attached);
            }
            gone
        };
        // Gone for good: its fit session ends with it.
        let ended = gone && {
            let mut fit = lock(&self.fit_session);
            let ended = fit.ready_at_ms.is_some();
            *fit = FitSession::default();
            ended
        };
        if ended {
            self.push_engine_state();
        }
        // Its outside prompts went with it (not at the first missed answer).
        if gone && self.outside.clear() {
            self.publish(Announce::OutsideJob);
        }
    }

    /// Re-checks a running owned engine's listening sockets (ARCH-068): a custom node can open
    /// a server long after the start.
    async fn check_still_loopback(&self, pids: &[u32]) -> Result<(), ErrorBody> {
        let sockets = self.sockets.clone();
        let listed = pids.to_vec();
        let exposed =
            tokio::task::spawn_blocking(move || exposed_sockets(&listed, sockets.as_ref()))
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);
        match exposed {
            Ok(exposed) if exposed.is_empty() => Ok(()),
            Ok(exposed) => Err(not_loopback(format!(
                "ComfyUI began listening on {}: it must listen on loopback only (ARCH-068), so \
                 the core stopped it. Check the custom nodes that open a server.",
                list_sockets(&exposed)
            ))),
            // A table that can't be read once isn't a finding; the next check reads it again.
            Err(why) => {
                tracing::warn!(error = %why, "ComfyUI's sockets could not be re-checked");
                Ok(())
            }
        }
    }

    /// Stops the owned engine `launcher` found listening off loopback, and says why on the
    /// `engines` topic.
    async fn stop_exposed(&self, launcher: u32, error: ErrorBody) {
        let mut ops = self.ops.lock().await;
        if ops.as_ref().map(|o| o.launcher.pid()) != Some(launcher) {
            return;
        }
        tracing::error!(error = %error.message, "the owned ComfyUI listens off loopback; it is stopped");
        if let Some(owned) = ops.take() {
            end(owned).await;
        }
        self.set_pids(Vec::new());
        self.store_view(STOPPED);
        let status = serde_json::to_value(self.status()).unwrap_or(Value::Null);
        self.events.publish(
            TOPIC,
            json!({"kind": "status", "engine": status, "error": error}),
        );
    }

    /// An owned engine with no suite job for `idle_free_after_s` is asked to free its models
    /// and memory, once until a job uses it again.
    async fn idle_free(&self, config: &ComfyConfig, client: &ComfyClient) {
        // An outside prompt uses the engine too: it is never freed under one.
        let busy = self.jobs.upgrade().is_some_and(|jobs| jobs.busy()) || self.outside.any();
        let now = self.clock.monotonic();
        let due = {
            let mut idle = lock(&self.idle);
            if busy {
                *idle = Idle {
                    last_used: now,
                    freed: false,
                };
                false
            } else {
                !idle.freed
                    && now.saturating_sub(idle.last_used)
                        >= Duration::from_secs(config.idle_free_after_s)
            }
        };
        if !due {
            return;
        }
        match client.free(true, true).await {
            Ok(()) => {
                lock(&self.idle).freed = true;
                tracing::info!(
                    idle_s = config.idle_free_after_s,
                    "the owned ComfyUI was idle; it was asked to free its models and memory"
                );
            }
            Err(e) => tracing::warn!(error = %e, "the idle ComfyUI's /free failed"),
        }
    }

    /// Records the engine answering on `port` as attached: its processes and where they
    /// listen.
    async fn observe_attached(&self, port: u16, stats: &Value) {
        let found = self.discover_attached(port).await;
        self.apply_attached(found, stats);
    }

    /// The process listening on `port`, it and its descendants, and where they listen (read
    /// off the runtime's threads).
    async fn discover_attached(&self, port: u16) -> (Option<u32>, Vec<u32>, Listen) {
        let sockets = self.sockets.clone();
        tokio::task::spawn_blocking(move || attached_processes(port, sockets.as_ref()))
            .await
            .unwrap_or((None, Vec::new(), Listen::Unknown))
    }

    /// Records a discovered attached engine. When its listener is another process than the one
    /// seen before, whoever runs it restarted it: `restart_needed` clears. A lookup that found
    /// no listener changes nothing there.
    fn apply_attached(&self, found: (Option<u32>, Vec<u32>, Listen), stats: &Value) {
        let (listener, pids, listen) = found;
        if let Some(now) = listener {
            let mut seen = lock(&self.attached);
            if seen.listener.is_some_and(|before| before != now) {
                self.restart_needed.store(false, Ordering::SeqCst);
            }
            *seen = AttachedSeen {
                listener: Some(now),
                unreachable_since: None,
            };
        }
        self.set_pids(pids);
        self.keep_argv(stats);
        self.set_view(View {
            class: EngineClass::Attached,
            state: EngineState::Ready,
            pid: listener,
            listen,
            version: version_of(stats),
        });
    }

    pub(crate) async fn start(&self) -> Result<EngineStatus, ErrorBody> {
        let (config, client) = self.configured()?;
        let cancel = lock(&self.start_cancel).clone();
        let mut ops = self.ops.lock().await;
        if ops.as_ref().is_some_and(Owned::running) {
            return Ok(self.status());
        }
        if cancel.is_cancelled() {
            return Err(start_cancelled());
        }
        if let Some(stale) = ops.take() {
            end(stale).await;
            self.set_pids(Vec::new());
        }
        if let Ok(stats) = client.system_stats().await {
            // Someone else's ComfyUI: attached, nothing to start.
            drop(ops);
            self.observe_attached(config.port, &stats).await;
            return Ok(self.status());
        }
        // Refused before anything starts (ARCH-068, ARCH-065); a ComfyUI already running was
        // attached above whatever the launch profile says (plan 4a ruling, 2026-10-24).
        let args = config.launch_args()?;
        let root = config.root.clone().filter(|r| r.is_dir()).ok_or_else(|| {
            not_configured(
                "[engines.comfyui] root is not set or is not a folder: the core starts ComfyUI \
                 only from its own folder."
                    .to_string(),
            )
        })?;
        let python = config
            .python_path()
            .filter(|p| p.is_file())
            .ok_or_else(|| {
                not_configured(
                    "ComfyUI's Python was not found: set [engines.comfyui] python, or keep a venv \
                 where the default search looks (<root>\\..\\.venv, <root>\\venv, \
                 <root>\\..\\python_embeded)."
                        .to_string(),
                )
            })?;
        lock(&self.output).clear();
        lock(&self.errors).clear();
        let owned = self.launch(python, args, root, config.engine_env())?;
        let pid = owned.launcher.pid();
        tracing::info!(pid, port = config.port, "the owned ComfyUI is starting");
        self.set_pids(vec![pid]);
        self.set_view(View {
            class: EngineClass::Owned,
            state: EngineState::Starting,
            pid: Some(pid),
            listen: Listen::Unknown,
            version: None,
        });
        let checked = match self.wait_ready(&owned, client, &cancel).await {
            Ok(stats) => self
                .check_loopback(&owned, config.port)
                .await
                .map(|pids| (stats, pids)),
            Err(e) => Err(e),
        };
        let (stats, pids) = match checked {
            Ok(ready) => ready,
            Err(e) => {
                end(owned).await;
                self.set_pids(Vec::new());
                self.set_view(STOPPED);
                return Err(e);
            }
        };
        self.set_pids(pids);
        self.restart_needed.store(false, Ordering::SeqCst);
        *lock(&self.attached) = AttachedSeen::default();
        self.touch();
        self.keep_argv(&stats);
        self.set_view(View {
            class: EngineClass::Owned,
            state: EngineState::Ready,
            pid: Some(pid),
            listen: Listen::Loopback,
            version: version_of(&stats),
        });
        *ops = Some(owned);
        tracing::info!(pid, "the owned ComfyUI is ready");
        Ok(self.status())
    }

    /// Starts `<python> <args>` in `root`, in a new kill-on-close Job Object, with the
    /// scrubbed environment `env` ([`ComfyConfig::engine_env`]); its output goes to the log and
    /// the start's tail.
    fn launch(
        &self,
        python: PathBuf,
        args: Vec<OsString>,
        root: PathBuf,
        env: Vec<(OsString, OsString)>,
    ) -> Result<Owned, ErrorBody> {
        let job = KillOnCloseJob::new()
            .map_err(|e| start_failed(format!("no Job Object for ComfyUI: {e}"), Vec::new()))?;
        let request = EngineSpawn {
            exe: python,
            args,
            cwd: root,
            env,
        };
        let (on_line, output_done) = self.output_sink();
        let launcher = spawn_engine(&request, &job, on_line).map_err(|e| {
            start_failed(
                format!(
                    "ComfyUI could not be started ({e}): {}",
                    request.exe.display()
                ),
                Vec::new(),
            )
        })?;
        Ok(Owned {
            job,
            launcher,
            output_done,
        })
    }

    /// Each output line into the core's log (ARCH-119) and the last [`OUTPUT_TAIL`] into the
    /// start's tail.
    /// The error output's last [`ERROR_TAIL`] lines too, paths removed (an exit keeps them).
    /// The receiver is closed when the sink is dropped: both readers have ended.
    fn output_sink(&self) -> (OnLine, tokio::sync::watch::Receiver<()>) {
        let tail = self.output.clone();
        let errors = self.errors.clone();
        let (open, output_done) = tokio::sync::watch::channel(());
        // The profile folder's forms, worked out once for the engine's run.
        let profile = Profile::of(Some(&self.env.user_profile().display().to_string()));
        let sink: OnLine = Box::new(move |stream: &str, line: &str| {
            // Held by the sink, so it drops, closing `output_done`, with the readers' last use.
            let _open = &open;
            tracing::info!(target: "engine.comfyui", stream, "{line}");
            {
                let mut tail = lock(&tail);
                if tail.len() == OUTPUT_TAIL {
                    tail.pop_front();
                }
                tail.push_back(line.to_string());
            }
            if stream == "stderr" {
                let mut errors = lock(&errors);
                if errors.len() == ERROR_TAIL {
                    errors.pop_front();
                }
                errors.push_back(without_paths(line, &profile));
            }
        });
        (sink, output_done)
    }

    /// Records an exit the suite didn't cause, the newest ([`EngineExit`]).
    fn record_exit(&self, how: ExitKind) {
        let mut exit = lock(&self.exit);
        let seq = exit.as_ref().map_or(1, |e| e.seq + 1);
        *exit = Some(EngineExit { seq, how });
    }

    /// The newest exit the suite didn't cause, this core run (the `engine_exited` detector).
    pub(crate) fn last_exit(&self) -> Option<EngineExit> {
        lock(&self.exit).clone()
    }

    fn output_tail(&self) -> Vec<String> {
        lock(&self.output).iter().cloned().collect()
    }

    /// Waits until the engine answers `/system_stats`; fails when it exits first, takes longer
    /// than [`START_TIMEOUT`], or `cancel` fires (a stop or restart, or the core stopping).
    async fn wait_ready(
        &self,
        owned: &Owned,
        client: &ComfyClient,
        cancel: &CancellationToken,
    ) -> Result<Value, ErrorBody> {
        let deadline = tokio::time::Instant::now() + START_TIMEOUT;
        loop {
            if cancel.is_cancelled() {
                return Err(start_cancelled());
            }
            if let Ok(Some(code)) = owned.launcher.exit_code() {
                return Err(start_failed(
                    format!("ComfyUI exited with code {code} before it answered."),
                    self.output_tail(),
                ));
            }
            // A refused connection can take seconds on Windows: the cancel doesn't wait for it.
            let answered = tokio::select! {
                () = cancel.cancelled() => return Err(start_cancelled()),
                answered = client.system_stats() => answered,
            };
            if let Ok(stats) = answered {
                return Ok(stats);
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(start_failed(
                    format!(
                        "ComfyUI did not answer within {} s.",
                        START_TIMEOUT.as_secs()
                    ),
                    self.output_tail(),
                ));
            }
            tokio::select! {
                () = cancel.cancelled() => return Err(start_cancelled()),
                () = tokio::time::sleep(READY_POLL) => {}
            }
        }
    }

    /// The engine's processes once it answers, after checking that the one answering on
    /// `port` is among them and that every listening socket of every one is on loopback
    /// (ARCH-068), read through the core's socket table.
    async fn check_loopback(&self, owned: &Owned, port: u16) -> Result<Vec<u32>, ErrorBody> {
        let pids = owned.job.pids().map_err(|e| {
            not_loopback(format!(
                "ComfyUI's processes could not be listed, so its sockets can't be checked: {e}"
            ))
        })?;
        let sockets = self.sockets.clone();
        let listed = pids.clone();
        let found = tokio::task::spawn_blocking(move || {
            let listener = pid_listening_on(port);
            let exposed = exposed_sockets(&listed, sockets.as_ref());
            (listener, exposed)
        })
        .await
        .map_err(|e| not_loopback(format!("the socket check did not run: {e}")))?;
        match found {
            (Ok(Some(listener)), _) if !pids.contains(&listener) => Err(start_failed(
                format!(
                    "Another program (process {listener}) answers on port {port}; the ComfyUI \
                     the core started is not the one listening."
                ),
                self.output_tail(),
            )),
            (_, Err(why)) => Err(not_loopback(why)),
            (_, Ok(exposed)) if !exposed.is_empty() => Err(not_loopback(format!(
                "ComfyUI listened on {}: it must listen on loopback only (ARCH-068), so the \
                     core stopped it. Check extra_args and any custom node that opens a server.",
                list_sockets(&exposed)
            ))),
            _ => Ok(pids),
        }
    }

    /// Cancels every start begun so far: the next start gets a fresh token.
    fn cancel_starts(&self) {
        let fresh = self.stopped.child_token();
        std::mem::replace(&mut *lock(&self.start_cancel), fresh).cancel();
    }

    pub(crate) async fn stop(&self) -> Result<EngineStatus, ErrorBody> {
        self.cancel_starts();
        let mut ops = self.ops.lock().await;
        if let Some(owned) = ops.take() {
            end(owned).await;
            self.set_pids(Vec::new());
            self.set_view(STOPPED);
            tracing::info!("the owned ComfyUI was stopped");
            return Ok(self.status());
        }
        drop(ops);
        self.refuse_attached().await?;
        Ok(self.status())
    }

    /// `engine.attached` when an engine the core didn't start answers.
    async fn refuse_attached(&self) -> Result<(), ErrorBody> {
        let (Some(config), Some(client)) = (&self.config, &self.client) else {
            return Ok(());
        };
        if let Ok(stats) = client.system_stats().await {
            self.observe_attached(config.port, &stats).await;
            return Err(ErrorBody::new(
                &codes::ENGINE_ATTACHED,
                "This ComfyUI was started outside the suite (it is attached), so the suite never \
                 stops or restarts it. Stop it where it was started.",
                "",
            ));
        }
        Ok(())
    }

    pub(crate) async fn restart(&self) -> Result<EngineStatus, ErrorBody> {
        self.cancel_starts();
        {
            let mut ops = self.ops.lock().await;
            match ops.take() {
                Some(owned) => {
                    end(owned).await;
                    self.set_pids(Vec::new());
                    self.set_view(STOPPED);
                }
                None => {
                    drop(ops);
                    self.refuse_attached().await?;
                }
            }
        }
        self.start().await
    }

    pub(crate) async fn ensure_ready(&self) -> Result<ComfyEndpoint, ErrorBody> {
        let (config, client) = self.configured()?;
        self.touch();
        let owned = {
            let ops = self.ops.lock().await;
            ops.as_ref().is_some_and(Owned::running)
        };
        if let Ok(stats) = client.system_stats().await {
            if !owned {
                self.observe_attached(config.port, &stats).await;
            }
            return Ok(self.endpoint());
        }
        if !owned && config.autostart && config.root.is_some() {
            self.start().await?;
            return Ok(self.endpoint());
        }
        Err(ErrorBody::new(
            &codes::COMFYUI_UNREACHABLE,
            format!(
                "ComfyUI isn't answering on {}. Start it (engines.start), or set \
                 [engines.comfyui] autostart = true and root so the suite starts it.",
                self.url()
            ),
            "",
        ))
    }

    /// The scheduler's unload (`/free`), for an owned or attached engine; best effort, and
    /// at most [`UNLOAD_TIMEOUT`]: whether it worked, failed or timed out, it then ends, so the
    /// scheduler carries on. Whether ComfyUI confirmed it.
    pub(crate) async fn unload(&self) -> bool {
        let Some(client) = &self.client else {
            return false;
        };
        match tokio::time::timeout(UNLOAD_TIMEOUT, client.free(true, true)).await {
            Ok(Ok(())) => {
                lock(&self.idle).freed = true;
                true
            }
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "ComfyUI's /free for the GPU lease failed");
                false
            }
            Err(_) => {
                tracing::warn!(
                    timeout_s = UNLOAD_TIMEOUT.as_secs(),
                    "ComfyUI's /free for the GPU lease did not answer in time; the unload counts as failed"
                );
                false
            }
        }
    }

    /// The `StopEngines` step: the supervisor ends and an owned engine is stopped.
    pub(crate) async fn shutdown(&self) {
        self.stopped.cancel();
        // Paid outside prompts still open stay open in the suite `state.db`: the next core
        // records them (ruling P3-R27).
        let mut ops = self.ops.lock().await;
        if let Some(owned) = ops.take() {
            end(owned).await;
            self.set_pids(Vec::new());
            self.set_view(STOPPED);
            tracing::info!("the owned ComfyUI was stopped with the core");
        }
    }
}

/// `[engines.comfyui]` of `env`'s `suite.toml`; no file is no table.
fn read_config(env: &Env) -> Result<Option<ComfyConfig>, String> {
    match env.read_suite_toml() {
        Ok(text) => ComfyConfig::from_suite_toml(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("suite.toml can't be read: {e}")),
    }
}

/// `system.comfyui_version` of a `/system_stats` answer.
fn version_of(stats: &Value) -> Option<String> {
    stats["system"]["comfyui_version"]
        .as_str()
        .map(str::to_string)
}

/// `line` with each path left out (QA-109: an exit's last lines name no folder), by the one
/// rule the core and the apps share ([`lil_platform::path_text::without_paths`]): the
/// user-profile folder in each of its forms (`profile`) goes whole, a profile name with spaces
/// too, and each path, a relative one among them, becomes `<path>` up to the next clear break
/// (the rule cuts when unsure: a quote or bracket a name may hold is no break); the words
/// before a rooted path, the text after a `"` that ends a path, and a web address's scheme and
/// host stay. Public for the tests that feed an engine's error line through it.
#[doc(hidden)]
pub fn without_paths(line: &str, profile: &Profile) -> String {
    lil_platform::path_text::without_paths(line, profile)
}

/// Ends every process of an owned engine and waits (at most [`STOP_TIMEOUT`]) until each has
/// exited. Termination is asynchronous, so the wait is on each process itself (handles opened
/// before the job is ended, so no pid can be reused meanwhile), not on the job's list. Dropping
/// the job afterwards ends anything left.
async fn end(owned: Owned) {
    let others: Vec<ProcessHandle> = owned
        .job
        .pids()
        .unwrap_or_default()
        .into_iter()
        .filter(|pid| *pid != owned.launcher.pid())
        .filter_map(|pid| lil_platform::process::open(pid).ok())
        .collect();
    if let Err(e) = owned.job.terminate() {
        tracing::warn!(error = %e, "ComfyUI's Job Object could not be ended; killing its processes");
        let _ = owned.launcher.kill();
        for p in &others {
            let _ = p.kill();
        }
    }
    let exited = async {
        let _ = owned.launcher.wait().await;
        for p in &others {
            let _ = p.wait().await;
        }
    };
    if tokio::time::timeout(STOP_TIMEOUT, exited).await.is_err() {
        tracing::warn!(
            "ComfyUI's processes were still there after the stop; the Job Object is closed"
        );
    }
    drop(owned);
}

/// The process listening on `port` (`None`: none), it and its descendants, and where they
/// listen.
fn attached_processes(port: u16, sockets: &dyn SocketTable) -> (Option<u32>, Vec<u32>, Listen) {
    let Ok(Some(listener)) = pid_listening_on(port) else {
        return (None, Vec::new(), Listen::Unknown);
    };
    let mut pids = vec![listener];
    match descendants(listener) {
        Ok(more) => pids.extend(more),
        Err(e) => {
            tracing::warn!(error = %e, "the attached ComfyUI's child processes can't be listed")
        }
    }
    let listen = match exposed_sockets(&pids, sockets) {
        Ok(exposed) if exposed.is_empty() => Listen::Loopback,
        Ok(_) => Listen::AllInterfaces,
        Err(_) => Listen::Unknown,
    };
    (Some(listener), pids, listen)
}

/// Every listening socket of `pids` that is not on a loopback address.
///
/// # Errors
/// Why a process's sockets could not be read.
fn exposed_sockets(
    pids: &[u32],
    sockets: &dyn SocketTable,
) -> Result<Vec<(u32, SocketAddr)>, String> {
    let rows = sockets
        .listening_of(pids)
        .map_err(|e| format!("the listening sockets of ComfyUI's processes can't be read: {e}"))?;
    Ok(rows
        .into_iter()
        .filter(|(_, a)| !a.ip().is_loopback())
        .collect())
}

/// `<address> (process <pid>), …`.
fn list_sockets(exposed: &[(u32, SocketAddr)]) -> String {
    exposed
        .iter()
        .map(|(pid, addr)| format!("{addr} (process {pid})"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn not_configured(message: String) -> ErrorBody {
    ErrorBody::new(&codes::ENGINE_NOT_CONFIGURED, message, "")
}

fn not_loopback(message: String) -> ErrorBody {
    ErrorBody::new(&codes::COMFYUI_NOT_LOOPBACK, message, "")
}

/// A start that a stop, a restart or the core's stop ended before the engine answered.
fn start_cancelled() -> ErrorBody {
    start_failed(
        "The start was cancelled: the engine was stopped or restarted, or the core is \
         stopping, before it answered."
            .to_string(),
        Vec::new(),
    )
}

/// `comfyui.start_failed`; the engine's last output lines are untrusted detail (ARCH-060).
fn start_failed(message: String, tail: Vec<String>) -> ErrorBody {
    let mut error = ErrorBody::new(&codes::COMFYUI_START_FAILED, message, "");
    error.detail = output_tail_detail(&tail);
    error
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    /// An exit's last lines name no folder (QA-109): every path goes, in any spelling, up to
    /// the next clear break, and the text before it and after a `"` that ends it stays; a web
    /// address with nothing after its host stays.
    #[test] // spec: QA-109
    fn without_paths_leaves_out_every_path() {
        let profile = |dir: &str| Profile::with_forms(Some(dir), |_| None, |_| None);
        let fake = profile(r"C:\Users\Fake");
        let without_paths = |line: &str| super::without_paths(line, &fake);
        assert_eq!(
            without_paths(r#"  File "C:\Users\Fake\ComfyUI\main.py", line 12, in <module>"#),
            r#"  File "<path>", line 12, in <module>"#
        );
        assert_eq!(
            without_paths("OSError: [Errno 28] No space left: C:/Users/Fake/out/a.png"),
            "OSError: [Errno 28] No space left: <path>"
        );
        assert_eq!(
            without_paths(r"--output-directory=D:\models (\\nas\share\x)"),
            "--output-directory=<path>"
        );
        assert_eq!(
            without_paths("To see the GUI go to: http://127.0.0.1:8188/"),
            "To see the GUI go to: http://127.0.0.1:8188/"
        );
        assert_eq!(
            without_paths("RuntimeError: CUDA out of memory."),
            "RuntimeError: CUDA out of memory."
        );
        // A profile folder with spaces goes whole, unquoted too, in any case; a quoted path
        // with spaces is one path, and the rest of its line goes with it (a
        // quote a name may hold ends no path).
        let spaced = profile(r"C:\Users\Fake User");
        assert_eq!(
            super::without_paths(r"C:\Users\Fake User\ComfyUI\x.py", &spaced),
            "<path>"
        );
        assert_eq!(
            super::without_paths(r"error in c:\users\fake user\ComfyUI\x.py, line 3", &spaced),
            "error in <path>"
        );
        assert_eq!(
            super::without_paths(r"cwd: C:\Users\Fake User", &spaced),
            "cwd: <path>"
        );
        assert_eq!(
            without_paths(r#"can't open 'D:\My Models\a b.safetensors' now"#),
            "can't open '<path>"
        );
    }

    /// A new fit session starts only for another known process: a lookup that finds no
    /// listener keeps the session and the pid it knew, and a first known pid joins the session
    /// it found.
    #[test] // spec: ARCH-071, APP-132
    fn a_listener_lookup_that_finds_none_keeps_the_fit_session() {
        use super::{EngineClass, session_process};
        let (a, o) = (EngineClass::Attached, EngineClass::Owned);
        assert_eq!(session_process(None, (a, Some(7))), (true, (a, Some(7))));
        assert_eq!(
            session_process(Some((a, Some(7))), (a, None)),
            (false, (a, Some(7))),
            "a failed lookup is no new process"
        );
        assert_eq!(
            session_process(Some((a, Some(7))), (a, Some(7))),
            (false, (a, Some(7)))
        );
        assert_eq!(
            session_process(Some((a, None)), (a, Some(7))),
            (false, (a, Some(7))),
            "a first known pid joins the session"
        );
        assert_eq!(
            session_process(Some((a, Some(7))), (a, Some(8))),
            (true, (a, Some(8))),
            "another listener"
        );
        assert_eq!(
            session_process(Some((a, Some(7))), (o, Some(7))),
            (true, (o, Some(7))),
            "another class"
        );
        assert_eq!(
            session_process(Some((o, None)), (o, None)),
            (false, (o, None))
        );
    }

    use lil_platform::fs::SystemProbe;
    use lil_platform::sockets::OsSockets;
    use lil_platform::{Clock, IdSource};
    use lil_testkit::{FakeClock, SeqIds, TestEnv};

    use super::*;
    use crate::meter::{UsageCtx, UsageDraft};
    use crate::state::StateRegistry;
    use crate::store::FailPoints;
    use crate::telemetry::{HwSources, PowerSettings, TickMode};
    use crate::workspace::WorkspaceHub;

    /// A usage sink that keeps nothing.
    struct NoUsage;

    impl UsageSink for NoUsage {
        fn record<'a>(
            &'a self,
            _u: UsageDraft,
            _ctx: UsageCtx,
        ) -> futures_util::future::BoxFuture<'a, ()> {
            Box::pin(std::future::ready(()))
        }
    }

    fn inventory(models: usize) -> Inventory {
        let file = |n: usize| super::super::inventory::ModelFile {
            path: format!(r"checkpoints\m{n}.safetensors"),
            dir: None,
            hidden: false,
            size: 4,
            sha256: None,
            family: None,
            file_key: None,
        };
        Inventory {
            files: (0..models).map(file).collect(),
            refreshed: "2026-10-30T10:00:00Z".to_string(),
            argv: Vec::new(),
            unread: Vec::new(),
        }
    }

    /// Reads the `engines` topic's events up to a marker published after them: their kinds.
    async fn kinds_until_marker(
        events: &EventBus,
        rx: &mut tokio::sync::mpsc::Receiver<String>,
    ) -> Vec<String> {
        events.publish_marker(TOPIC, json!({"kind": "marker"}));
        let mut kinds = Vec::new();
        loop {
            let line = tokio::time::timeout(Duration::from_secs(30), rx.recv())
                .await
                .expect("the marker arrives")
                .expect("the stream stays open");
            let line: Value = serde_json::from_str(&line).unwrap();
            if line["params"]["topic"] != TOPIC {
                continue;
            }
            let kind = line["params"]["data"]["kind"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            if kind == "marker" {
                return kinds;
            }
            kinds.push(kind);
        }
    }

    /// An inventory a job refreshed in a readiness epoch the engine has left since is only
    /// `models.report`'s: no `status` event says it (it would carry no inventory to tell it by),
    /// and the engine's current inventory stays none; the newest one of the run is kept. One of
    /// the current epoch is told on the topic and is the current one.
    #[tokio::test] // spec: CORE-130, CORE-164
    async fn an_inventory_from_an_overtaken_epoch_is_only_the_reports() {
        let env = TestEnv::new();
        let states = Arc::new(StateRegistry::open(&env.env, Arc::new(|_: &str| {})).unwrap());
        let clock: Arc<dyn Clock> = FakeClock::new();
        let events = Arc::new(EventBus::new(clock.clone()));
        let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
        let hub = WorkspaceHub::new(
            env.env.clone(),
            states.clone(),
            events.clone(),
            clock.clone(),
            ids.clone(),
            FailPoints::none(),
            Arc::new(SystemProbe),
            Default::default(),
        );
        let jobs = Jobs::new(
            states.clone(),
            hub,
            events.clone(),
            clock.clone(),
            ids,
            FailPoints::none(),
        );
        let telemetry = Telemetry::start(
            HwSources::none(),
            env.env.local_dir().join("telemetry.db"),
            clock.clone(),
            PowerSettings::default(),
            events.clone(),
            TickMode::Manual,
        );
        let comfy = Comfy::new(
            &env.env,
            jobs,
            telemetry,
            events.clone(),
            clock,
            Arc::new(NoUsage),
            Arc::new(OsSockets),
        );
        let (tx, mut rx) = tokio::sync::mpsc::channel(64);
        events.attach(1, tx);
        events
            .subscribe(1, &[TOPIC.to_string()], &BTreeMap::new())
            .await;
        // The engine has become ready twice: epoch 1's job finishes in epoch 2.
        comfy.ready.send_modify(|(epoch, ready)| {
            *epoch = 2;
            *ready = true;
        });

        comfy.set_inventory(1, inventory(3));
        assert_eq!(
            kinds_until_marker(&events, &mut rx).await,
            Vec::<String>::new()
        );
        assert!(comfy.current_inventory().is_none());
        assert_eq!(comfy.last_inventory().unwrap().files.len(), 3);

        comfy.set_inventory(2, inventory(5));
        assert_eq!(kinds_until_marker(&events, &mut rx).await, ["status"]);
        assert_eq!(comfy.current_inventory().unwrap().files.len(), 5);
        assert_eq!(comfy.last_inventory().unwrap().files.len(), 5);

        let states = states.clone();
        drop(comfy);
        tokio::task::spawn_blocking(move || states.close())
            .await
            .unwrap();
    }
}
