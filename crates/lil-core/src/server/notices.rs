//! How the core reaches you: the notifier's toasts, and the confirmations that wait for you.

use std::sync::Arc;

use lil_protocol::codes;
use serde_json::Value;

use super::register::DesktopParts;
use super::start::Core;
use crate::confirm::{Confirm, MCP_CONFIRMATION, NotificationPath, UiPresence};
use crate::desktop::DesktopWatch;
use crate::events::{CORE_PROCESS, Op, PlaceComponent};
use crate::interchange::{Notifier, NotifierParts};
use crate::jobs::Jobs;
use crate::meter::Caps;

/// Starts the notifier (APP-146): the toasts, and the confirmations' notification path.
pub(super) async fn start_notifier(
    core: Core<'_>,
    desktop: &DesktopParts,
    desktop_watch: &Arc<DesktopWatch>,
) -> Arc<Notifier> {
    let Core { cfg, events, .. } = core;
    Notifier::start(NotifierParts {
        desktop: desktop.desktop.clone(),
        watch: desktop_watch.clone(),
        settings: desktop.settings.clone(),
        events: events.clone(),
        apps: desktop.ui_apps.clone(),
        env: cfg.env.clone(),
        clock: cfg.clock.clone(),
        ids: cfg.ids.clone(),
    })
    .await
}

/// Builds the confirmations (ARCH-052–055): stage 5's confirm half, answered by the apps, or
/// waiting for you through the notifier's toasts. Loads the suite's pending ones.
pub(super) async fn load_confirmations(
    core: Core<'_>,
    notifier: &Arc<Notifier>,
    caps: &Arc<Caps>,
) -> Arc<Confirm> {
    let Core {
        cfg, events, state, ..
    } = core;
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
    confirm
}

/// Tells the notifier of the jobs: their batches, each job's end and the held ones.
pub(super) async fn follow_jobs(core: Core<'_>, notifier: &Arc<Notifier>, jobs: &Arc<Jobs>) {
    notifier.set_jobs(jobs).await;
    // Whether a suite window is in front as each job ends, before its final row (P4a-R7).
    {
        let notifier = Arc::downgrade(notifier);
        jobs.set_end_hook(Arc::new(move |id: &crate::jobs::JobId| {
            if let Some(notifier) = notifier.upgrade() {
                notifier.job_ending(id);
            }
        }));
    }
    // One restart-hold toast per recovery that holds jobs not counted in one yet (P4a-R41;
    // owner decision 2026-10-26: once per held batch, kept in the suite state.db), set before
    // any recovery.
    notifier.set_state(core.state.suite_db());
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
}
