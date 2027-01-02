//! What the core repairs and marks after an earlier run: the suite's before it serves, the
//! default workspace's once that is open.

use std::path::PathBuf;
use std::sync::Arc;

use lil_protocol::codes;
use serde_json::{Value, json};

use super::register::Modules;
use super::start::Core;
use crate::confirm::Confirm;
use crate::events::{CORE_PROCESS, EventBus, Op, PlaceComponent};
use crate::jobs::Jobs;
use crate::meter::{Caps, Meter};
use crate::telemetry;

/// Settles the suite's cap reservations, usage rows and jobs of an earlier core run.
pub(super) async fn recover_suite(
    events: &Arc<EventBus>,
    caps: &Arc<Caps>,
    meter: &Arc<Meter>,
    jobs: &Arc<Jobs>,
) {
    // A dead core's held reservations, decided by its calls' usage rows before the meter's
    // recovery removes them (CORE-088); then the usage rows a dead core left become `pending`
    // lines (CORE-071), but only after a successful repair, so a failed repair finds the rows
    // again at the next start (ruling P3-R33).
    let start = caps.repair_then_recover(meter).await;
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
}

/// Opens the default workspace, if there is one, in a task of its own, and recovers what an
/// earlier core run left in it. `models` is ComfyUI's models folder, measured with it.
pub(super) fn open_default_workspace(
    core: Core<'_>,
    jobs: &Arc<Jobs>,
    modules: &Modules,
    confirm: &Arc<Confirm>,
    models: Option<PathBuf>,
) {
    let Core { hub, telemetry, .. } = core;
    if let Some(ws) = hub.default_ref() {
        let (hub, jobs, telemetry) = (hub.clone(), jobs.clone(), telemetry.clone());
        let confirm = confirm.clone();
        let meter = modules.meter.clone();
        let caps = modules.caps.clone();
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
}
