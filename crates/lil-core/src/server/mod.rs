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
//!
//! This file holds [`RunningCore`] and the start's entry; the start's phases are in `start` and
//! the files it calls, and a new module's tools and jobs are registered in `register`.
//!
//! [`AgentConfirm`]: crate::confirm::AgentConfirm
//! [`Caps`]: crate::meter::Caps
//! [`Engines::observe`]: crate::engines::Engines::observe
//! [`EnginesOutput`]: outputs::EnginesOutput
//! [`MeterSettle`]: crate::meter::MeterSettle

mod asset_use;
mod diagnostics;
mod jobs;
mod notices;
mod open;
mod outputs;
mod recover;
mod register;
mod serve;
mod shutdown;
mod start;
mod suite_settings;
mod thread;
mod watch;

use std::sync::Arc;

use lil_platform::session_end::{SessionEndSim, SessionEndWatcher};
use lil_protocol::{SpanKind, SpanStatus, codes};
use serde_json::Value;
use tokio::task::JoinHandle;

use self::start::start_serving;
pub use self::thread::{CoreThread, start_in_thread};
use crate::config::{CoreConfig, CoreExit};
use crate::confirm::Confirm;
use crate::desktop::{DesktopSettingsStore, DesktopWatch, UiApps};
use crate::diagnostics::Diagnostics;
use crate::events::{CORE_PROCESS, EventBus, Op, PlaceComponent};
use crate::interchange::Notifier;
use crate::lifecycle::{DrainReason, Lifecycle, ShutdownReport};
use crate::projects::ActiveProjects;
use crate::state::{OnFatal, StateRegistry};
use crate::telemetry::Telemetry;
use crate::tools::{Dispatcher, Registry, TestGates};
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
/// supervisor tells the reporting route
/// ([`databases_closing`](crate::events::DiagnosticsSink::databases_closing)): a step of the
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

/// [`start()`] with the pipe already claimed: the binary claims it before it opens its log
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
/// first call in it tries again), ticks the idle check every
/// [`IDLE_TICK`](crate::lifecycle::IDLE_TICK) (or `idle_after`, if a test channel set it
/// shorter), watches the session end and, on a test channel, the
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
