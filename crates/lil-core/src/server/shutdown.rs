//! How the core stops: what holds it up and the steps its shutdown takes, the supervisor that
//! waits for a drain and shuts down in order, and the restart a fix asks for.

use std::io;
use std::sync::Arc;

use lil_platform::session_end::SessionEndWatcher;
use lil_protocol::codes;
use serde_json::Value;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::register::DesktopParts;
use super::start::Core;
use crate::confirm::Confirm;
use crate::desktop::{AutoPause, DesktopWatch, KeepAwake, start_autopause, start_keep_awake};
use crate::diagnostics::{CoreRestart, Diagnostics};
use crate::engines::Engines;
use crate::events::{CORE_PROCESS, DiagnosticsSink, Op, PlaceComponent, Reporter};
use crate::jobs::Jobs;
use crate::lifecycle::{DrainReason, Lifecycle, ShutdownReport};
use crate::state::StateRegistry;
use crate::store::FailPoints;
use crate::telemetry::Telemetry;
use crate::workspace::WorkspaceHub;

/// Adds what holds the core up (its idle blockers) and its shutdown's steps, in their order, and
/// starts the auto-pause and keep-awake, which the shutdown stops.
pub(super) fn set_blockers_and_steps(
    core: Core<'_>,
    jobs: &Arc<Jobs>,
    desktop: &DesktopParts,
    desktop_watch: &Arc<DesktopWatch>,
    engines: &Arc<Engines>,
    confirm: &Arc<Confirm>,
) -> (Arc<AutoPause>, Arc<KeepAwake>) {
    let Core {
        events, lifecycle, ..
    } = core;
    lifecycle.add_blocker(jobs.clone());
    // The auto-pause and keep-awake (CORE-160, ARCH-127).
    let autopause = start_autopause(desktop_watch, jobs.clone(), desktop.settings.current());
    let keep_awake = start_keep_awake(
        desktop.desktop.clone(),
        jobs.clone(),
        desktop.settings.current(),
        events.diagnostics_sink(),
    );
    // Outside ComfyUI jobs keep the core up, and a running one holds a requested drain only
    // (ARCH-020, ARCH-023, ARCH-069); the poller runs while the engine is ready.
    let outside = engines.outside_watch();
    outside.follow_drain(lifecycle);
    lifecycle.add_blocker(outside);
    engines.observe();
    lifecycle.add_blocker(confirm.clone());
    lifecycle.add_shutdown_step(engines.cancel_prompts_step());
    lifecycle.add_shutdown_step(jobs.persist_interrupted_step());
    lifecycle.add_shutdown_step(engines.stop_engines_step());
    (autopause, keep_awake)
}

/// `restart_core` (QA-112, APP-034): a requested drain, after which the next app connection
/// starts a new core. Held weakly: the jobs hold Diagnostics, which holds the fixes.
pub(super) struct RestartByDrain {
    pub(super) lifecycle: std::sync::Weak<Lifecycle>,
    pub(super) jobs: std::sync::Weak<crate::jobs::Jobs>,
}

impl CoreRestart for RestartByDrain {
    fn interrupts(&self) -> String {
        if self.jobs.upgrade().is_some_and(|j| j.has_work()) {
            "the queued and running jobs".to_string()
        } else {
            "nothing, since no job is queued or running".to_string()
        }
    }

    fn restart(&self) {
        if let Some(lifecycle) = self.lifecycle.upgrade() {
            tracing::info!("a fix restarts the core");
            lifecycle.begin_drain(DrainReason::Requested);
        }
    }
}

/// What the shutdown supervisor owns.
pub(super) struct Supervised {
    pub(super) lifecycle: Arc<Lifecycle>,
    pub(super) state: Arc<StateRegistry>,
    pub(super) hub: Arc<WorkspaceHub>,
    pub(super) stop: CancellationToken,
    pub(super) serving: JoinHandle<io::Result<()>>,
    pub(super) helpers: Vec<JoinHandle<()>>,
    pub(super) telemetry: Arc<Telemetry>,
    /// Its store is closed once the pipe is.
    pub(super) diagnostics: Arc<Diagnostics>,
    /// The core's reporting route, told when the databases are about to close.
    pub(super) route: DiagnosticsSink,
    pub(super) session_end: Option<Arc<SessionEndWatcher>>,
    /// Stopped once the pipe is closed; keep-awake releases its request then.
    pub(super) desktop_tasks: (Arc<AutoPause>, Arc<KeepAwake>),
    pub(super) failpoints: Arc<FailPoints>,
}

/// Waits for a drain (or for the listener to fail, which is fatal), then shuts down in the
/// order of [`RunningCore`](super::RunningCore)'s docs.
pub(super) async fn supervise(s: Supervised) -> ShutdownReport {
    let Supervised {
        lifecycle,
        state,
        hub,
        stop,
        mut serving,
        helpers,
        telemetry,
        diagnostics,
        route,
        session_end,
        desktop_tasks,
        failpoints,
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

    // Sampling stops and telemetry.db is flushed and closed; it is disposable, so nothing
    // else waits on it.
    let closed = telemetry.shutdown().await;
    // Through the route's end, so the report and its pass carry the close's operation.
    let sink: &dyn Reporter = &*diagnostics;
    if closed.is_ok() {
        sink.pass(
            &codes::CORE_UPKEEP_FAILED,
            PlaceComponent::Process,
            CORE_PROCESS,
            Op::of("server.close_telemetry"),
        );
    }
    if let Err(e) = closed {
        tracing::warn!(error = %e, "telemetry.db did not close cleanly");
        // The diagnostics' store is still open: it closes once the pipe is.
        sink.report(
            &codes::CORE_UPKEEP_FAILED,
            PlaceComponent::Process,
            CORE_PROCESS,
            Op::of("server.close_telemetry"),
            &format!(
                "The hardware history (telemetry.db) did not close cleanly as the core stopped: {e}"
            ),
            Value::Null,
        );
    }

    // From here on a step the core runs by itself may find its database gone: that is the stop,
    // no problem to report ([`RunningCore`]'s docs).
    route.databases_closing();
    // The open workspaces close before the state databases (module docs). It is part of the
    // state step, so the report's steps stay as plan 2 named them.
    hub.close_all().await;

    // The state databases close before the pipe is released (module docs).
    let closing = state.clone();
    let closed = tokio::task::spawn_blocking(move || closing.close()).await;
    if closed.is_ok() {
        sink.pass(
            &codes::CORE_BUG,
            PlaceComponent::Process,
            CORE_PROCESS,
            Op::of("server.close_state"),
        );
    }
    if let Err(e) = closed {
        tracing::error!(error = %e, "closing the state databases failed");
        sink.report(
            &codes::CORE_BUG,
            PlaceComponent::Process,
            CORE_PROCESS,
            Op::of("server.close_state"),
            &format!("Closing the core's databases failed: {e}"),
            crate::events::panics::joined(&e, Value::Null),
        );
    }
    report.steps.push("state.close");
    // A test may run code here, or hold the shutdown.
    let _ = failpoints.hit("server.state_closed");

    stop.cancel();
    if served_early.is_none() {
        match serving.await {
            Ok(Ok(())) => {}
            // Not findings: the core is stopping anyway, and the pipe goes with it.
            Ok(Err(e)) => tracing::info!(error = %e, "the pipe listener failed while stopping"),
            Err(e) => tracing::info!(error = %e, "the pipe listener ended while stopping"),
        }
    }
    report.steps.push("pipe.close");
    // As late as the store takes it: what is left can hardly end the shutdown abnormally.
    sink.pass(
        &codes::CORE_BUG,
        PlaceComponent::Process,
        CORE_PROCESS,
        Op::of("server.shutdown"),
    );
    // No call is left to record an error: the store commits what it holds and closes.
    let _ = tokio::task::spawn_blocking(move || diagnostics.store().close()).await;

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
