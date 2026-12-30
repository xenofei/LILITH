//! How the core wires its jobs ([`crate::jobs`]) and its engines ([`crate::engines`]).

use std::path::PathBuf;
use std::sync::Arc;

use super::register::Modules;
use super::start::Core;
use super::suite_settings::power_settings;
use crate::engines::Engines;
use crate::inbox::Inbox;
use crate::jobs::scheduler::GpuScheduler;
use crate::jobs::{Estimator, Jobs};
use crate::meter::Caps;
use crate::telemetry;

/// Sets the estimate each job takes at submission, from the telemetry's history (CORE-161).
pub(super) fn set_estimator(core: Core<'_>, jobs: &Arc<Jobs>, caps: &Arc<Caps>) {
    let Core {
        cfg,
        events,
        telemetry,
        ..
    } = core;
    let display = {
        let caps = caps.clone();
        Arc::new(move || caps.display_currency())
    };
    jobs.set_estimator(Estimator::new(
        telemetry.clone(),
        &power_settings(&cfg.env, &events.diagnostics_sink()),
        display,
    ));
}

/// Starts the engines (ARCH-064): they register the node-install handler, and are the
/// scheduler's engine processes and unload (ARCH-071). Their tools find them from here on.
pub(super) async fn start_engines(
    core: Core<'_>,
    jobs: &Arc<Jobs>,
    modules: &Modules,
) -> Arc<Engines> {
    let Core {
        cfg,
        events,
        telemetry,
        ..
    } = core;
    let engines = Engines::new(
        cfg.env.clone(),
        jobs.clone(),
        telemetry.clone(),
        events.clone(),
        cfg.clock.clone(),
        cfg.failpoints.clone(),
        modules.meter.clone(),
        cfg.sockets.clone(),
    );
    let _ = modules.engine_slot.set(engines.clone());
    engines.startup().await;
    engines
}

/// Starts the inbox, which checks the output folder again when the engine becomes ready or
/// stops.
pub(super) fn start_inbox(core: Core<'_>, inbox: &Arc<Inbox>, engines: &Arc<Engines>) {
    let Core { lifecycle, .. } = core;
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
}

/// Sets the jobs' admission, the GPU scheduler, which every telemetry sample kicks, and stops
/// them starting queued jobs once a drain begins. ComfyUI's models folder, if there is one.
pub(super) fn set_admission(
    core: Core<'_>,
    jobs: &Arc<Jobs>,
    engines: &Arc<Engines>,
) -> Option<PathBuf> {
    let Core {
        telemetry,
        lifecycle,
        ..
    } = core;
    jobs.set_admission(GpuScheduler::new(telemetry.clone(), engines.clone()));
    // ComfyUI's models folder is measured with the workspace (CORE-061).
    let models = engines
        .comfy_config()
        .and_then(|c| c.root.as_ref())
        .map(|root| root.join("models"));
    if models.is_some() {
        telemetry.set_sizes_probe(telemetry::sizes_probe(None, models.clone()));
    }
    let kicked = Arc::downgrade(jobs);
    telemetry.on_sample(Box::new(move || {
        if let Some(jobs) = kicked.upgrade() {
            jobs.kick();
        }
    }));
    jobs.stop_on_drain(lifecycle.drain_token());
    models
}
