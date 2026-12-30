//! What the core watches and sweeps while it serves: its idle time, the expired confirmations, the
//! end of the Windows session, the PC's sleep, a test's parent process and the connected apps'
//! processes.

use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use lil_platform::process;
use lil_platform::session_end::{PowerEvent, SessionEnd, SessionEndWatcher};
use lil_protocol::CallerKind;
use tokio::task::JoinHandle;

use super::start::Core;
use crate::config::{ParentWatchFault, ParentWatchStep};
use crate::confirm::Confirm;
use crate::desktop::DesktopWatch;
use crate::diagnostics::Diagnostics;
use crate::interchange::thumbs::ThumbService;
use crate::lifecycle::{DrainReason, IDLE_TICK, Lifecycle};
use crate::session::Session;
use crate::telemetry::{self, Telemetry};
use crate::tools::integrity_tools::Integrity;
use crate::transport::ConnObserver;

/// Starts everything that runs beside the calls until the core stops: the idle-time steps, the
/// clean-ups, the sweeps and the watches. The tasks the shutdown ends, and the session-end
/// window, if there is one.
pub(super) fn start_watches(
    core: Core<'_>,
    integrity: &Arc<Integrity>,
    thumbs: &Arc<ThumbService>,
    confirm: &Arc<Confirm>,
    diagnostics: &Arc<Diagnostics>,
    desktop_watch: &Arc<DesktopWatch>,
) -> (Vec<JoinHandle<()>>, Option<Arc<SessionEndWatcher>>) {
    let Core {
        cfg,
        events,
        lifecycle,
        ..
    } = core;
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
            Arc::downgrade(diagnostics),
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
                Arc::downgrade(diagnostics),
                every,
                lifecycle.drain_token(),
            ),
        ));
        // Diagnostics watches itself (QA-117): the heartbeats' lateness, the clock jumps and
        // its health's changes, as often as the detectors run.
        helpers.push(tokio::spawn(crate::diagnostics::watch_by_itself(
            Arc::downgrade(diagnostics),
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
    (helpers, session_end)
}

/// Tracks each verified `ui:*` connection's process in the telemetry with role `app` while it
/// is connected (P4a-R27): Hardware's "who's using the GPU" shows the app, and a later plan's
/// RAM admission reads its working set. A process with two connections stays tracked until
/// both closed; a connection whose process Windows didn't report (pid 0) isn't tracked.
pub(super) struct AppTracker {
    telemetry: Arc<Telemetry>,
    /// Each tracked connection's process.
    conns: std::sync::Mutex<HashMap<u64, u32>>,
}

impl AppTracker {
    pub(super) fn new(telemetry: Arc<Telemetry>) -> AppTracker {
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
                tracing::info!("the session-end window was sent WM_CLOSE from outside; ignored");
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
/// (in-process tests, [`parent_watch_fault`](crate::config::CoreConfig::parent_watch_fault)) runs
/// before each step, and its `Err` is that step's.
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
