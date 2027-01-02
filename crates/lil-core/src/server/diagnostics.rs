//! How the core wires its diagnostics ([`crate::diagnostics`]) to the modules they read, ask and
//! tell.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::shutdown::RestartByDrain;
use super::start::Core;
use crate::confirm::Confirm;
use crate::diagnostics::envrecord::CORE_START;
use crate::diagnostics::fixes::build_claims;
use crate::diagnostics::{
    CheckSources, DetectorSources, Diagnostics, DiagnosticsSources, DiagnosticsToast, Fixes, Store,
};
use crate::engines::Engines;
use crate::engines::tools::EnginesSlot;
use crate::events::Reporter;
use crate::interchange::{Notifier, NotifyOutcome};
use crate::jobs::Jobs;
use crate::tools::{AssetServices, DoctorChecks, Registry};

/// The fixes a build claims ([`build_claims`]).
pub(super) type Claims = Vec<(String, i64, u32)>;

/// Builds the diagnostics, opens the core start's run, and makes them the bus's reporter.
pub(super) fn build(
    core: Core<'_>,
    engine_slot: &EnginesSlot,
    store: Store,
    core_run: &str,
) -> (Arc<Diagnostics>, Claims) {
    let Core {
        cfg,
        events,
        hub,
        telemetry,
        ..
    } = core;
    // The diagnostics (P4a-R24): recent errors from the dispatcher, the bundle, and the
    // versions of the apps that say hello.
    let looked_at = Arc::downgrade(hub);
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
        store,
    );
    diagnostics.run_opened(CORE_START, core_run);
    // Before the route, which hands over the passes of the start so far.
    let claims = cfg.fix_claims.clone().unwrap_or_else(build_claims);
    diagnostics.holds_fixes(&claims);
    // The reporting route (QA-106): from here every module's report reaches Diagnostics, and
    // the ones made so far are handed over.
    events.set_reporter(&(diagnostics.clone() as Arc<dyn Reporter>));
    (diagnostics, claims)
}

/// The diagnostics checks (QA-108): the doctor's, in the default workspace; a check that
/// needs the engine reads whether it is ready; `git_floor` runs git with the core's git
/// environment, and `torch_build` reads ComfyUI's `/system_stats` at each run.
pub(super) fn set_checks(
    core: Core<'_>,
    diagnostics: &Arc<Diagnostics>,
    registry: &Registry,
    engine_slot: &EnginesSlot,
) {
    let Core { cfg, hub, .. } = core;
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
}

/// Diagnostics' notifications (QA-115): the findings that need you, through the notifier's
/// rules; those queued since Diagnostics started go first.
pub(super) fn set_toasts(diagnostics: &Arc<Diagnostics>, notifier: &Arc<Notifier>) {
    let notifier = Arc::downgrade(notifier);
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

/// Connects the fixes and the orphans, once the confirmations and the jobs exist.
/// `undone_known_since` is when this start replaced the diagnostics store, if it did.
pub(super) async fn connect_fixes(
    core: Core<'_>,
    diagnostics: &Arc<Diagnostics>,
    confirm: &Arc<Confirm>,
    jobs: &Arc<Jobs>,
    asset_services: &AssetServices,
    claims: Claims,
    undone_known_since: Option<i64>,
) {
    let Core {
        cfg,
        hub,
        lifecycle,
        ..
    } = core;
    // The fixes (QA-112): asking through the confirmations, restarting the core by draining
    // it; then this build's claims (PDF-R12) make the open findings its commits fixed
    // `verifying`.
    diagnostics.set_fixes(Fixes::new(
        confirm,
        cfg.ids.clone(),
        Arc::new(RestartByDrain {
            lifecycle: Arc::downgrade(lifecycle),
            jobs: Arc::downgrade(jobs),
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
    let weak = Arc::downgrade(diagnostics);
    hub.set_put_back_hook(Arc::new(move |ws, put_back| {
        if let Some(d) = weak.upgrade() {
            d.put_back_at_recovery(&ws.id, &put_back);
        }
    }));
    let weak = Arc::downgrade(diagnostics);
    hub.set_undone_put_backs_hook(Arc::new(move |ws| {
        let undone = weak.upgrade().and_then(|d| d.undone_put_backs(&ws.id));
        (undone, undone_known_since)
    }));
}

/// The environment the core started in (QA-110), taken in a task of its own in the core
/// start's span: the pipe never waits on it, and the run's end waits for it.
pub(super) fn record_environment(core: Core<'_>, diagnostics: &Arc<Diagnostics>, core_run: &str) {
    diagnostics.run_recording(CORE_START, core_run);
    let recorder = diagnostics.clone();
    let failpoints = core.cfg.failpoints.clone();
    let key = core_run.to_string();
    tokio::spawn(crate::events::span::in_current(async move {
        let held =
            tokio::task::spawn_blocking(move || failpoints.hit("diagnostics.before_env_record"));
        let _ = held.await;
        recorder.run_recorded(CORE_START, &key, None).await;
    }));
}

/// The detectors (QA-109): the volumes of the default workspace, the local data and the
/// model folder; the jobs a pause or a restart holds; the open workspaces' git locks and
/// whether git runs (ARCH-083); on a test channel the knobs' free space, held time and git.
/// They only read.
pub(super) fn set_detectors(
    core: Core<'_>,
    diagnostics: &Arc<Diagnostics>,
    jobs: &Arc<Jobs>,
    engines: &Arc<Engines>,
    models: Option<PathBuf>,
) {
    let Core { cfg, hub, .. } = core;
    let (hub, local) = (hub.clone(), cfg.env.local_dir());
    let opened = hub.clone();
    let git_running: crate::diagnostics::detectors::GitRunning = match cfg.git_running {
        Some(runs) => Arc::new(move || Ok(runs)),
        None => Arc::new(crate::diagnostics::detectors::git_running),
    };
    let held = Arc::downgrade(jobs);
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
            held_jobs: Arc::new(move || held.upgrade().map(|j| j.held_jobs()).unwrap_or_default()),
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
