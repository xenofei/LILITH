//! What the core watches while it serves: its idle time, the expired confirmations, the end of
//! the Windows session, the PC's sleep, a test's parent process and the connected apps' processes.

use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use lil_platform::process;
use lil_platform::session_end::{PowerEvent, SessionEnd};
use lil_protocol::CallerKind;

use crate::config::{ParentWatchFault, ParentWatchStep};
use crate::confirm::Confirm;
use crate::desktop::DesktopWatch;
use crate::lifecycle::{DrainReason, IDLE_TICK, Lifecycle};
use crate::session::Session;
use crate::telemetry::{self, Telemetry};
use crate::transport::ConnObserver;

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
pub(super) async fn tick_idle(lifecycle: Arc<Lifecycle>, idle_after: Duration) {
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
pub(super) async fn sweep_confirmations(confirm: Arc<Confirm>) {
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        confirm.sweep().await;
    }
}

/// The session-end window's messages: a query is only logged (another application can
/// still cancel the logoff); the end of the session begins the drain.
pub(super) async fn watch_session_end(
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
pub(super) async fn watch_power(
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
pub(super) async fn watch_test_parent(
    pid: u32,
    lifecycle: Arc<Lifecycle>,
    fault: Option<ParentWatchFault>,
) {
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
