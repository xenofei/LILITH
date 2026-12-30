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
//!   recent error) and a router observer (the apps' build ids for the bundle). Their store,
//!   `diagnostics.db` in the local folder (PDF-R6), is opened here and closed once the pipe
//!   is.
//! - The ComfyUI inbox ([`crate::inbox`], CORE-179, P4b-R32) is built before the dispatcher,
//!   with `suite.toml`'s `[engines.comfyui] watch_output` as read at start and the asset
//!   services' `thumbs` slot; its tools are registered there. It learns the owned engine's
//!   output folder through [`EnginesOutput`] over the engines' slot, is kicked when the engine
//!   becomes ready or stops, and gives the thumbnail clean-up its entries' hashes. Its watch
//!   and its daily retention pass end at the drain.

mod asset_use;
mod open;
mod outputs;
mod shutdown;
mod suite_settings;
mod thread;
mod watch;

use std::path::Path;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use lil_platform::desktop::{Desktop, HandlerState, real_desktop};
use lil_platform::desktop_fake::FakeDesktop;
use lil_platform::session_end::{SessionEndSim, SessionEndWatcher};
use lil_protocol::{SpanKind, SpanStatus, codes};
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use self::asset_use::ServerAssetUse;
use self::open::{open_suite_state, start_telemetry, test_start_gate, used_before};
use self::outputs::EnginesOutput;
use self::shutdown::{RestartByDrain, Supervised, supervise};
use self::suite_settings::{
    power_settings, preempt_agent_batches, thumbnail_cache_cap_mib, watch_output,
};
pub use self::thread::{CoreThread, start_in_thread};
use self::watch::{
    AppTracker, sweep_confirmations, tick_idle, watch_power, watch_session_end, watch_test_parent,
};
use crate::config::{CoreConfig, CoreExit};
use crate::confirm::{AgentConfirm, Confirm, MCP_CONFIRMATION, NotificationPath, UiPresence};
use crate::desktop::{
    DesktopSettingsStore, DesktopWatch, UiApps, start_autopause, start_keep_awake,
};
use crate::diagnostics::envrecord::CORE_START;
use crate::diagnostics::fixes::build_claims;
use crate::diagnostics::{
    CheckSources, DetectorSources, Diagnostics, DiagnosticsSources, DiagnosticsToast, Fixes,
    STORE_FILE, Store, register_diagnostics_tools,
};
use crate::docs::{Holds, TestHolds, register_doc_tools, register_test_hold};
use crate::engines::Engines;
use crate::engines::tools::{EnginesSlot, register_engine_test_tools, register_engine_tools};
use crate::events::{CORE_PROCESS, EventBus, Op, PlaceComponent, Reporter, spawn_watched};
use crate::inbox::{Inbox, InboxOptions, STABLE_WAIT, register_inbox_tools};
use crate::interchange::thumbs::{ThumbOptions, ThumbService, register_thumbs_tools};
use crate::interchange::{
    Interchange, Notifier, NotifierParts, NotifyOutcome, register_interchange_tools,
};
use crate::jobs::Estimator;
use crate::jobs::scheduler::GpuScheduler;
use crate::lifecycle::{DrainReason, Lifecycle, ShutdownReport};
use crate::meter::{Caps, Meter, MeterSettle, register_caps_tools, register_meter_tools};
use crate::projects::ActiveProjects;
use crate::resources::{Resources, register_resource_tools, spawn_personal_maintenance};
use crate::rpc::RpcRouter;
use crate::state::{OnFatal, StateRegistry};
use crate::store::Personal;
use crate::telemetry::{self, Telemetry};
use crate::tools::backup_tools::{BackupParts, Backups, RestoreJob, RunJob, register_backup_tools};
use crate::tools::integrity_tools::{
    Integrity, IntegrityJob, IntegrityParts, register_integrity_tools,
};
use crate::tools::{
    AssetServices, Dispatcher, DoctorChecks, PipelineHooks, Registry, TestGates, TestJobHandler,
    ToolEstimates, core_registry, register_desktop_tools, register_hw_tick,
    register_telemetry_tools, register_test_desktop,
};
use crate::transport::serve_with;
pub use crate::transport::{
    ConnCtx, ConnObserver, Listener, MAX_IN_FLIGHT_PER_CONN, OUTBOUND_CAPACITY, Router,
    ServerStats, claim_pipe, serve,
};
use crate::workspace::WorkspaceHub;

/// A core that is serving.
///
/// Its shutdown (ARCH-021) runs in a supervisor task once a drain begins: the lifecycle's
/// wait and shutdown steps ([`Lifecycle::run_shutdown`]), then the state databases are closed
/// (the queued jobs run, the actors stop), and only then is the pipe closed. A new core can
/// claim the pipe only after this one has stopped writing `state.db`, so its clean-up of
/// stale `running` idempotency rows never races calls of this one.
///
/// Diagnostics' store closes last, once the pipe is. Right before the first database closes, the
/// supervisor tells the reporting route ([`DiagnosticsSink::databases_closing`]): a step of the
/// core's own that still runs then finds its database gone, which is the stop and no problem, so
/// from then on the route takes `core.bug` alone. What the shutdown itself reports goes to
/// Diagnostics directly.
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
    /// The diagnostics, held weakly (the jobs hold them): only for in-process tests
    /// ([`RunningCore::diagnostics`]).
    diagnostics: std::sync::Weak<Diagnostics>,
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

    /// Tests only: the diagnostics, while the core holds them, so an in-process test can run a
    /// detector at the moment it chooses. Nothing else should read them from here.
    #[doc(hidden)]
    pub fn diagnostics(&self) -> Option<Arc<Diagnostics>> {
        self.diagnostics.upgrade()
    }

    /// The jobs (tests: that a stopped core frees them).
    #[doc(hidden)]
    pub fn jobs(&self) -> &Arc<crate::jobs::Jobs> {
        self.dispatcher.jobs()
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

    /// Tests only: whether the shutdown has ended, its last step included, so a test can do
    /// something after it.
    #[doc(hidden)]
    pub fn has_stopped(&self) -> bool {
        self.shutdown.is_finished()
    }

    /// Waits until the core has shut down. The report's `reason` says why and its `exit_code` is
    /// the process exit code; its `steps` end with `state.close` and `pipe.close`.
    pub async fn wait(self) -> ShutdownReport {
        let sink = self.events.diagnostics_sink();
        match self.shutdown.await {
            Ok(report) => report,
            Err(e) => {
                tracing::error!(error = %e, "the shutdown supervisor ended abnormally");
                sink.report(
                    &codes::CORE_BUG,
                    PlaceComponent::Process,
                    CORE_PROCESS,
                    Op::of("server.shutdown"),
                    &format!("The core's shutdown ended abnormally: {e}"),
                    crate::events::panics::joined(&e, Value::Null),
                );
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
    crate::events::panics::install();
    let pipe = listener.name().to_string();
    let lifecycle = Lifecycle::new(cfg.clock.clone(), cfg.idle_after);
    let on_fatal: OnFatal = {
        // Held weakly: the lifecycle holds the jobs and the confirmations (its blockers), which
        // hold the state databases that keep this hook, so a strong hold would be a loop that
        // keeps the whole core (its telemetry, bus and stores) alive after it stops.
        let lifecycle = Arc::downgrade(&lifecycle);
        Arc::new(move |what: &str| match lifecycle.upgrade() {
            Some(lifecycle) => {
                tracing::error!(what, "fatal error; the core stops");
                lifecycle.begin_drain(DrainReason::Fatal(what.to_string()));
            }
            None => tracing::info!(
                what,
                "a fatal error after the core stopped; there is nothing left to drain"
            ),
        })
    };
    // The bus first: its reporting route reaches Diagnostics once that is built, and holds
    // what the state databases report before then.
    let events = Arc::new(EventBus::new(cfg.clock.clone()));
    // The core start runs in its own span (an `internal` one, QA-107), its run recorded with
    // the environment it started in (QA-110).
    let span = events.open_span(SpanKind::Internal, Vec::new());
    let started = span
        .clone()
        .scope(start_serving(
            cfg,
            listener,
            pipe,
            lifecycle,
            on_fatal,
            events.clone(),
        ))
        .await;
    span.set_status(if started.is_ok() {
        SpanStatus::Ok
    } else {
        SpanStatus::Error
    });
    events.end_span(&span);
    started
}

/// The rest of [`start_claimed`], in the core start's span. Boxed: its body is large, and a
/// plain `fn` compiles it here once instead of again in the binary that awaits it.
fn start_serving(
    cfg: CoreConfig,
    listener: Listener,
    pipe: String,
    lifecycle: Arc<Lifecycle>,
    on_fatal: OnFatal,
    events: Arc<EventBus>,
) -> BoxFuture<'static, Result<RunningCore, CoreExit>> {
    Box::pin(start_serving_unboxed(
        cfg, listener, pipe, lifecycle, on_fatal, events,
    ))
}

async fn start_serving_unboxed(
    cfg: CoreConfig,
    listener: Listener,
    pipe: String,
    lifecycle: Arc<Lifecycle>,
    on_fatal: OnFatal,
    events: Arc<EventBus>,
) -> Result<RunningCore, CoreExit> {
    // The core start's run (QA-110), keyed by its span.
    let core_run = crate::events::span::current().map_or_else(String::new, |s| s.id().to_string());
    test_start_gate(&cfg.env).await;
    // Every start makes the suite `state.db` before the diagnostics store.
    let used_before = used_before(&cfg.env);
    let state = match open_suite_state(&cfg.env, on_fatal, events.diagnostics_sink()) {
        Ok(state) => Arc::new(state),
        Err(exit) => {
            drop(listener);
            return Err(exit);
        }
    };
    let test_gates = Arc::new(TestGates::new());
    // The diagnostics store (QA-105), opened with the bus so the event log keeps every event
    // this core publishes but APP-134's leave-outs (QA-106; the store's sink leaves them out).
    let diagnostics_store = Store::open_after(
        &cfg.env.local_dir().join(STORE_FILE),
        cfg.clock.clone(),
        used_before,
    );
    let undone_known_since = diagnostics_store.replaced_at();
    // Every event is kept redacted, its paths cut, from the first (Appendix M "App reports").
    diagnostics_store.set_event_scrub(crate::diagnostics::event_scrub(cfg.env.clone()));
    events.set_sink(diagnostics_store.event_sink());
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
            cap_bytes: crate::interchange::thumbs::cap_bytes(thumbnail_cache_cap_mib(
                &cfg.env,
                &events.diagnostics_sink(),
            )),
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
        power_settings(&cfg.env, &events.diagnostics_sink()),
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
    interchange.set_diagnostics(events.diagnostics_sink());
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
    let looked_at = Arc::downgrade(&hub);
    let diagnostics = Diagnostics::new(
        cfg.env.clone(),
        cfg.clock.clone(),
        events.clone(),
        DiagnosticsSources {
            telemetry: Some(telemetry.clone()),
            engines: Some(engine_slot.clone()),
            probe: Some(cfg.probe.clone()),
            workspaces: Some(Arc::new(move || looked_at.upgrade()?.looked_at())),
            failpoints: Some(cfg.failpoints.clone()),
        },
        diagnostics_store,
    );
    diagnostics.run_opened(CORE_START, &core_run);
    // Before the route, which hands over the passes of the start so far.
    let claims = cfg.fix_claims.clone().unwrap_or_else(build_claims);
    diagnostics.holds_fixes(&claims);
    // The reporting route (QA-106): from here every module's report reaches Diagnostics, and
    // the ones made so far are handed over.
    events.set_reporter(&(diagnostics.clone() as Arc<dyn Reporter>));
    register_diagnostics_tools(&mut registry, &diagnostics);
    // `workspace.doctor`'s passing checks verify their findings (QA-114).
    let _ = asset_services.doctor_results.set(diagnostics.clone());
    // The diagnostics checks (QA-108): the doctor's, in the default workspace; a check that
    // needs the engine reads whether it is ready; `git_floor` runs git with the core's git
    // environment, and `torch_build` reads ComfyUI's `/system_stats` at each run.
    let ready_slot = engine_slot.clone();
    let stats_slot = engine_slot.clone();
    diagnostics.set_checks(
        crate::diagnostics::checks::registry(),
        CheckSources {
            doctor: Some(
                DoctorChecks::new(
                    hub.clone(),
                    cfg.probe.clone(),
                    &cfg.git_env,
                    registry.all_tools(),
                )
                .with_backups(registry.backups()),
            ),
            engine_ready: Arc::new(move || {
                ready_slot
                    .get()
                    .is_some_and(|e| e.comfy().ready_rx().borrow().1)
            }),
            git_env: cfg.git_env.clone(),
            git_versions: cfg.git_versions.clone(),
            torch_build: Arc::new(move || {
                let client = stats_slot.get().and_then(|e| e.comfy().client().cloned());
                Box::pin(async move {
                    match client {
                        Some(client) => client.torch_build().await.map_err(|e| e.to_string()),
                        None => Err("ComfyUI isn't set up".to_string()),
                    }
                })
            }),
            ..CheckSources::default()
        },
    );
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
    // Diagnostics' notifications (QA-115): the findings that need you, through the notifier's
    // rules; those queued since Diagnostics started go first.
    {
        let notifier = Arc::downgrade(&notifier);
        let ended = notifier.clone();
        diagnostics.set_toasts(
            Arc::new(move |toast: DiagnosticsToast| {
                let notifier = notifier.clone();
                Box::pin(async move {
                    let Some(notifier) = notifier.upgrade() else {
                        return false;
                    };
                    let outcome = notifier
                        .diagnostics(&toast.finding, &toast.title, &toast.body)
                        .await;
                    outcome == NotifyOutcome::Posted
                })
            }),
            Arc::new(move |tag: String| {
                let notifier = ended.clone();
                Box::pin(async move {
                    if let Some(notifier) = notifier.upgrade() {
                        notifier.diagnostics_ended(&tag).await;
                    }
                })
            }),
        );
    }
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
        Ok(n) => {
            if n > 0 {
                tracing::info!(count = n, "pending confirmations of an earlier core run");
            }
            events.diagnostics_sink().passed(
                &codes::CORE_UPKEEP_FAILED,
                PlaceComponent::Process,
                CORE_PROCESS,
                Op::of("server.load_confirmations"),
            );
        }
        Err(e) => {
            tracing::error!(error = %e, "the pending confirmations could not be read; a retry with its token finds each");
            let sink = events.diagnostics_sink();
            sink.report(
                &codes::CORE_UPKEEP_FAILED,
                PlaceComponent::Process,
                CORE_PROCESS, Op::of("server.load_confirmations"),
                &format!("The confirmations still waiting from an earlier core run could not be read; a retry with its token finds each: {e}"),
                Value::Null,
            );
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
    let personal = Arc::new(
        Personal::new(
            cfg.env.data_dir().join("resources"),
            cfg.clock.clone(),
            cfg.ids.clone(),
            cfg.probe.clone(),
        )
        .with_diagnostics(
            events
                .diagnostics_sink()
                .at(PlaceComponent::Process, CORE_PROCESS),
        ),
    );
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
    // The fixes (QA-112): asking through the confirmations, restarting the core by draining
    // it; then this build's claims (PDF-R12) make the open findings its commits fixed
    // `verifying`.
    diagnostics.set_fixes(Fixes::new(
        &confirm,
        cfg.ids.clone(),
        Arc::new(RestartByDrain {
            lifecycle: Arc::downgrade(&lifecycle),
            jobs: Arc::downgrade(&jobs),
        }),
    ));
    // It reads the store (the records the occurrences happened under).
    let claiming = diagnostics.clone();
    let _ = tokio::task::spawn_blocking(move || {
        claiming.claim_from_build(&claims, lil_protocol::BUILD_ID)
    })
    .await;
    // The orphans (CORE-038, PDF-R19): `orphan.put_back` and `orphan.trash` run as fix runs, and
    // what recovery puts back at a workspace's open is recorded as one you can undo.
    let _ = asset_services.orphan_fixes.set(diagnostics.clone());
    let weak = Arc::downgrade(&diagnostics);
    hub.set_put_back_hook(Arc::new(move |ws, put_back| {
        if let Some(d) = weak.upgrade() {
            d.put_back_at_recovery(&ws.id, &put_back);
        }
    }));
    let weak = Arc::downgrade(&diagnostics);
    hub.set_undone_put_backs_hook(Arc::new(move |ws| {
        let undone = weak.upgrade().and_then(|d| d.undone_put_backs(&ws.id));
        (undone, undone_known_since)
    }));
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
        &power_settings(&cfg.env, &events.diagnostics_sink()),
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
    jobs.set_preempt_agent_batches(preempt_agent_batches(&cfg.env, &events.diagnostics_sink()));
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
    // The environment the core started in (QA-110), taken in a task of its own in the core
    // start's span: the pipe never waits on it, and the run's end waits for it.
    diagnostics.run_recording(CORE_START, &core_run);
    {
        let recorder = diagnostics.clone();
        let failpoints = cfg.failpoints.clone();
        let key = core_run.clone();
        tokio::spawn(crate::events::span::in_current(async move {
            let held = tokio::task::spawn_blocking(move || {
                failpoints.hit("diagnostics.before_env_record")
            });
            let _ = held.await;
            recorder.run_recorded(CORE_START, &key, None).await;
        }));
    }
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
    // A job's final failure is a recent error.
    jobs.add_completion(diagnostics.clone());
    // The detectors (QA-109): the volumes of the default workspace, the local data and the
    // model folder; the jobs a pause or a restart holds; the open workspaces' git locks and
    // whether git runs (ARCH-083); on a test channel the knobs' free space, held time and git.
    // They only read.
    {
        let (hub, local, models) = (hub.clone(), cfg.env.local_dir(), models.clone());
        let opened = hub.clone();
        let git_running: crate::diagnostics::detectors::GitRunning = match cfg.git_running {
            Some(runs) => Arc::new(move || Ok(runs)),
            None => Arc::new(crate::diagnostics::detectors::git_running),
        };
        let held = Arc::downgrade(&jobs);
        let volume: crate::diagnostics::detectors::ReadVolume = match cfg.volume_free {
            Some(free_bytes) => Arc::new(move |path: &Path| {
                crate::diagnostics::detectors::read_volume(path)
                    .map(|v| crate::diagnostics::detectors::VolumeRead { free_bytes, ..v })
            }),
            None => Arc::new(crate::diagnostics::detectors::read_volume),
        };
        diagnostics.set_detectors(
            crate::diagnostics::detectors::registry(),
            DetectorSources {
                folders: Arc::new(move || {
                    let mut folders = Vec::new();
                    if let Some(ws) = hub.default_ref() {
                        folders.push((crate::diagnostics::detectors::WORKSPACE_FOLDER, ws.path));
                    }
                    folders.push(("the local data", local.clone()));
                    if let Some(models) = &models {
                        folders.push((crate::diagnostics::detectors::MODEL_FOLDER, models.clone()));
                    }
                    folders
                }),
                models_unread: engines.comfy_unread(),
                volume,
                held_jobs: Arc::new(move || {
                    held.upgrade().map(|j| j.held_jobs()).unwrap_or_default()
                }),
                job_held_after: cfg
                    .job_held_after
                    .unwrap_or(crate::diagnostics::detectors::JOB_HELD_AFTER),
                git_locks: Arc::new(move || {
                    opened
                        .opened()
                        .into_iter()
                        .map(|w| crate::diagnostics::detectors::WorkspaceGit {
                            id: w.ws.id.clone(),
                            root: w.ws.path.clone(),
                            gate: w.store.git_gate().clone(),
                        })
                        .collect()
                }),
                git_running,
            },
        );
    }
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
        Ok(n) => {
            if n > 0 {
                tracing::info!(
                    count = n,
                    "cap reservations of an earlier core run were repaired"
                );
            }
            events.diagnostics_sink().passed(
                &codes::CAP_RESERVATIONS_HELD,
                PlaceComponent::Process,
                CORE_PROCESS,
                Op::of("server.repair_caps"),
            );
        }
        Err(e) => {
            tracing::error!(code = %e.code, error = %e.message, "the cap reservations could not be repaired; they stay held, and the suite's usage rows stay, until the next start");
            let sink = events.diagnostics_sink();
            sink.report(
                &codes::CAP_RESERVATIONS_HELD,
                PlaceComponent::Process,
                CORE_PROCESS, Op::of("server.repair_caps"),
                &format!("The spending held for calls of an earlier core run could not be settled; it stays held until the next start: {}", e.message),
                json!({"code": e.code}),
            );
        }
    }
    match start.recovered {
        None => {}
        // The meter reports each call left pending itself (`usage.pending`).
        Some(Ok(n)) => {
            if n > 0 {
                tracing::info!(
                    count = n,
                    "usage records of an earlier core run were written"
                );
            }
            events.diagnostics_sink().passed(
                &codes::USAGE_PENDING,
                PlaceComponent::Process,
                CORE_PROCESS,
                Op::of("server.recover_usage"),
            );
        }
        Some(Err(e)) => {
            tracing::error!(code = %e.code, error = %e.message, "the suite's pending usage rows could not be recovered; the next start tries again");
            let sink = events.diagnostics_sink();
            sink.report(
                &codes::USAGE_PENDING,
                PlaceComponent::Process,
                CORE_PROCESS, Op::of("server.recover_usage"),
                &format!("The usage records an earlier core run left pending could not be written; the next start tries again: {}", e.message),
                json!({"code": e.code}),
            );
        }
    }
    match jobs.recover_suite().await {
        Ok(marked) => {
            if !marked.is_empty() {
                tracing::info!(
                    count = marked.len(),
                    "suite jobs of an earlier core run are interrupted; none runs again"
                );
            }
            events.diagnostics_sink().passed(
                &codes::CORE_UPKEEP_FAILED,
                PlaceComponent::Process,
                CORE_PROCESS,
                Op::of("server.recover_jobs"),
            );
        }
        Err(e) => {
            tracing::error!(code = %e.code, error = %e.message, "the suite jobs could not be recovered; the first job call tries again");
            let sink = events.diagnostics_sink();
            sink.report(
                &codes::CORE_UPKEEP_FAILED,
                PlaceComponent::Process,
                CORE_PROCESS, Op::of("server.recover_jobs"),
                &format!("The jobs an earlier core run left could not be marked as interrupted; the first job call tries again: {}", e.message),
                json!({"code": e.code}),
            );
        }
    }
    // A dead core's held job reservations, decided by their jobs once those are recovered.
    match caps.repair_jobs().await {
        Ok(n) => {
            if n > 0 {
                tracing::info!(
                    count = n,
                    "job cap reservations of an earlier core run were repaired"
                );
            }
            events.diagnostics_sink().passed(
                &codes::CAP_RESERVATIONS_HELD,
                PlaceComponent::Process,
                CORE_PROCESS,
                Op::of("server.repair_job_caps"),
            );
        }
        Err(e) => {
            tracing::error!(code = %e.code, error = %e.message, "the job cap reservations could not be repaired; they stay held until the next start");
            let sink = events.diagnostics_sink();
            sink.report(
                &codes::CAP_RESERVATIONS_HELD,
                PlaceComponent::Process,
                CORE_PROCESS, Op::of("server.repair_job_caps"),
                &format!("The spending held for jobs of an earlier core run could not be settled; it stays held until the next start: {}", e.message),
                json!({"code": e.code}),
            );
        }
    }
    lifecycle.add_blocker(jobs.clone());
    // The auto-pause and keep-awake (CORE-160, ARCH-127).
    let autopause = start_autopause(&desktop_watch, jobs.clone(), desktop_settings.current());
    let keep_awake = start_keep_awake(
        desktop,
        jobs.clone(),
        desktop_settings.current(),
        events.diagnostics_sink(),
    );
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
        .with_observer(diagnostics.clone())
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
        let (rt, sink) = (Handle::current(), events.diagnostics_sink());
        spawn_watched(&rt, sink, "backup.retry_keys", async move {
            backups.retry_keys(&hub, &until).await;
        });
    }
    {
        // The left drives' retry runs for as long as the core serves: a live undo may leave one
        // too.
        let (backups, hub, until) = (backups.clone(), hub.clone(), lifecycle.drain_token());
        let (rt, sink) = (Handle::current(), events.diagnostics_sink());
        spawn_watched(&rt, sink, "backup.retry_left", async move {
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
                // Not a finding: the first call in the workspace opens it again, and its outcome
                // says why it can't.
                Err(e) => {
                    tracing::info!(workspace = %ws.path.display(), code = %e.code, error = %e.message, "the default workspace didn't open at start");
                }
                Ok(open) => {
                    let diagnostics = open.store.diagnostics();
                    let recovered = jobs.recover_workspace(&open).await;
                    if recovered.is_ok() {
                        diagnostics
                            .passed(&codes::CORE_UPKEEP_FAILED, Op::of("server.recover_jobs"));
                    }
                    if let Err(e) = recovered {
                        tracing::warn!(workspace = %ws.path.display(), code = %e.code, "the workspace's jobs could not be recovered; its first job call tries again");
                        diagnostics.report(
                            &codes::CORE_UPKEEP_FAILED, Op::of("server.recover_jobs"),
                            &format!("The workspace's jobs left by an earlier core run could not be marked as interrupted; its first job call tries again: {}", e.message),
                            json!({"code": e.code}),
                        );
                    }
                    // The meter's recovery only after a successful repair (ruling P3-R33).
                    let start = caps.repair_then_recover_workspace(&meter, &open).await;
                    if start.repaired.is_ok() {
                        diagnostics
                            .passed(&codes::CAP_RESERVATIONS_HELD, Op::of("server.repair_caps"));
                    }
                    if let Err(e) = start.repaired {
                        tracing::warn!(workspace = %ws.path.display(), code = %e.code, "the workspace's cap reservations could not be repaired; they stay held, and its usage rows stay, until the next start");
                        diagnostics.report(
                            &codes::CAP_RESERVATIONS_HELD, Op::of("server.repair_caps"),
                            &format!("The spending held for the workspace's calls of an earlier core run could not be settled; it stays held until the next start: {}", e.message),
                            json!({"code": e.code}),
                        );
                    }
                    if let Some(Ok(_)) = start.recovered {
                        diagnostics.passed(&codes::USAGE_PENDING, Op::of("server.recover_usage"));
                    }
                    if let Some(Err(e)) = start.recovered {
                        tracing::warn!(workspace = %ws.path.display(), code = %e.code, "the workspace's pending usage rows could not be recovered; the next start tries again");
                        diagnostics.report(
                            &codes::USAGE_PENDING, Op::of("server.recover_usage"),
                            &format!("The workspace's usage records an earlier core run left pending could not be written; the next start tries again: {}", e.message),
                            json!({"code": e.code}),
                        );
                    }
                    let loaded = confirm.load(&open.state).await;
                    if loaded.is_ok() {
                        diagnostics.passed(
                            &codes::CORE_UPKEEP_FAILED,
                            Op::of("server.load_confirmations"),
                        );
                    }
                    if let Err(e) = loaded {
                        tracing::warn!(workspace = %ws.path.display(), error = %e, "the workspace's pending confirmations could not be read");
                        diagnostics.report(
                            &codes::CORE_UPKEEP_FAILED, Op::of("server.load_confirmations"),
                            &format!("The workspace's confirmations still waiting from an earlier core run could not be read; a retry with its token finds each: {e}"),
                            Value::Null,
                        );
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
        // Slow operations: one watchdog over the open spans with a budget (QA-107, PDF-R5).
        tokio::spawn(crate::events::span::watch_span_budgets(events.clone())),
    ];
    // The diagnostics checks by themselves (QA-108): they read the lifecycle's quiet signal
    // and are never activity (ARCH-020).
    if let Some(every) = cfg.checks_every {
        let quiet = lifecycle.clone();
        helpers.push(tokio::spawn(crate::diagnostics::checks::run_by_themselves(
            Arc::downgrade(&diagnostics),
            Arc::new(move || quiet.quiet_for()),
            every,
            lifecycle.drain_token(),
        )));
    }
    // The detectors by themselves (QA-109): every minute on stable and dev; on a test channel
    // only at a test's period. They start no call, so they are never activity (ARCH-020).
    let detectors_every = cfg
        .detectors_every
        .or((!cfg.test_tools).then_some(crate::diagnostics::detectors::DETECTOR_INTERVAL));
    if let Some(every) = detectors_every {
        helpers.push(tokio::spawn(
            crate::diagnostics::detectors::run_by_themselves(
                Arc::downgrade(&diagnostics),
                every,
                lifecycle.drain_token(),
            ),
        ));
        // Diagnostics watches itself (QA-117): the heartbeats' lateness, the clock jumps and
        // its health's changes, as often as the detectors run.
        helpers.push(tokio::spawn(crate::diagnostics::watch_by_itself(
            Arc::downgrade(&diagnostics),
            every,
            lifecycle.drain_token(),
        )));
    }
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
        // Not a finding: the core still serves, and a logoff ends it as any process ends.
        Err(e) => {
            tracing::info!(error = %e, "no session-end window; a logoff will not drain the core");
            None
        }
    };
    diagnostics.run_closed(CORE_START, &core_run, true);
    let diagnostics_held = Arc::downgrade(&diagnostics);
    let shutdown = tokio::spawn(supervise(Supervised {
        lifecycle: lifecycle.clone(),
        state: state.clone(),
        hub: hub.clone(),
        stop,
        serving,
        helpers,
        telemetry: telemetry.clone(),
        diagnostics,
        route: events.diagnostics_sink(),
        session_end: session_end.clone(),
        desktop_tasks: (autopause, keep_awake),
        failpoints: cfg.failpoints.clone(),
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
        diagnostics: diagnostics_held,
        shutdown,
    })
}

/// The folder of the core executable, where installed apps' `apps\` folder is (APP-061).
fn core_dir() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_default()
}
