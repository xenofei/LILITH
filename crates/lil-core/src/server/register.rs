//! Where the core builds its modules and registers their tools and their jobs.
//!
//! A new module's tools are registered in the function of its group below, or in one of its own
//! that the start calls, and its jobs in [`job_handlers`].
//! The order counts: a module is built after those it takes, and every tool is registered before
//! the dispatcher takes the registry.

use std::sync::Arc;

use lil_platform::desktop::{Desktop, HandlerState, real_desktop};
use lil_platform::desktop_fake::FakeDesktop;

use super::diagnostics;
use super::outputs::EnginesOutput;
use super::start::Core;
use super::suite_settings::{power_settings, thumbnail_cache_cap_mib, watch_output};
use crate::desktop::{DesktopSettingsStore, UiApps};
use crate::diagnostics::{Diagnostics, Store, register_diagnostics_tools};
use crate::docs::{Holds, TestHolds, register_doc_tools, register_test_hold};
use crate::engines::Engines;
use crate::engines::tools::{EnginesSlot, register_engine_test_tools, register_engine_tools};
use crate::events::{CORE_PROCESS, PlaceComponent};
use crate::image::{picture_handlers, register_image_tools, rescue};
use crate::inbox::{Inbox, InboxOptions, STABLE_WAIT, register_inbox_tools};
use crate::interchange::thumbs::{ThumbOptions, ThumbService, register_thumbs_tools};
use crate::interchange::{Interchange, register_interchange_tools};
use crate::jobs::Jobs;
use crate::meter::{Caps, Meter, register_caps_tools, register_meter_tools};
use crate::resources::{Resources, register_resource_tools, spawn_personal_maintenance};
use crate::store::Personal;
use crate::tools::backup_tools::{BackupParts, Backups, RestoreJob, RunJob, register_backup_tools};
use crate::tools::integrity_tools::{
    Integrity, IntegrityJob, IntegrityParts, register_integrity_tools,
};
use crate::tools::{
    AssetServices, Registry, TestGates, TestJobHandler, core_registry, register_desktop_tools,
    register_hw_tick, register_telemetry_tools, register_test_desktop,
};

/// The modules [`modules`] built.
pub(super) struct Modules {
    /// The asset tools' late-bound slots.
    pub(super) asset_services: AssetServices,
    pub(super) thumbs: Arc<ThumbService>,
    pub(super) meter: Arc<Meter>,
    pub(super) caps: Arc<Caps>,
    pub(super) holds: Arc<Holds>,
    pub(super) test_holds: Arc<TestHolds>,
    pub(super) interchange: Arc<Interchange>,
    /// Filled once the jobs exist ([`super::jobs::start_engines`]).
    pub(super) engine_slot: EnginesSlot,
    pub(super) inbox: Arc<Inbox>,
}

/// Makes the registry with the core's own tools, and builds the modules that need no jobs: the
/// thumbnails, the meter, the caps, the holds, the interchange, the engines' slot and the inbox.
pub(super) fn modules(core: Core<'_>, test_gates: &Arc<TestGates>) -> (Registry, Modules) {
    let Core {
        cfg,
        events,
        state,
        hub,
        telemetry,
        ..
    } = core;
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
        test_gates,
        state,
        hub,
        &cfg.env,
        &cfg.probe,
        Arc::new(cfg.git_env.clone()),
        &asset_services,
    );
    // A restored resource's new id inside its file (CORE-037): `tools` never names `resources`.
    let _ = asset_services
        .resource_ids
        .set(Arc::new(crate::resources::ResourceIdEdit));
    register_telemetry_tools(&mut registry, telemetry);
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
    // the owned engine's output folder from the engines' slot, filled once the
    // jobs exist.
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
    let modules = Modules {
        asset_services,
        thumbs,
        meter,
        caps,
        holds,
        test_holds,
        interchange,
        engine_slot,
        inbox,
    };
    (registry, modules)
}

/// Builds the diagnostics on their opened store, and registers their tools and the thumbnail
/// cache's. Also the fixes this build claims, for [`diagnostics::connect_fixes`].
pub(super) fn diagnostics(
    core: Core<'_>,
    registry: &mut Registry,
    modules: &Modules,
    store: Store,
    core_run: &str,
) -> (Arc<Diagnostics>, diagnostics::Claims) {
    let (diagnostics, claims) = diagnostics::build(core, &modules.engine_slot, store, core_run);
    register_diagnostics_tools(registry, &diagnostics);
    // `workspace.doctor`'s passing checks verify their findings (QA-114).
    let _ = modules
        .asset_services
        .doctor_results
        .set(diagnostics.clone());
    diagnostics::set_checks(core, &diagnostics, registry, &modules.engine_slot);
    register_thumbs_tools(registry, &modules.thumbs);
    (diagnostics, claims)
}

/// What [`desktop`] built.
pub(super) struct DesktopParts {
    pub(super) desktop: Arc<dyn Desktop>,
    pub(super) settings: Arc<DesktopSettingsStore>,
    pub(super) ui_apps: Arc<UiApps>,
}

/// Opens the desktop and its settings, and registers their tools.
pub(super) fn desktop(core: Core<'_>, registry: &mut Registry) -> DesktopParts {
    let Core { cfg, events, .. } = core;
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
    register_desktop_tools(registry, &desktop_settings);
    let ui_apps = Arc::new(UiApps::default());
    if let Some(fake) = &fake_desktop {
        register_test_desktop(
            registry,
            fake.clone(),
            ui_apps.clone(),
            desktop_settings.clone(),
        );
    }
    DesktopParts {
        desktop,
        settings: desktop_settings,
        ui_apps,
    }
}

/// Builds the Libraries, the backups and the integrity pass, and registers their tools, and the
/// picture tools, whose model profiles are resources.
pub(super) fn libraries(
    core: Core<'_>,
    registry: &mut Registry,
    engine_slot: &EnginesSlot,
) -> (Arc<Backups>, Arc<Integrity>) {
    let Core {
        cfg,
        events,
        state,
        hub,
        ..
    } = core;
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
    let resources = Arc::new(Resources::new(personal.clone(), cfg.clock.clone()));
    register_resource_tools(registry, &resources);
    register_image_tools(registry, &resources, engine_slot);
    // The backups (Appendix L): their tools and the `backups` topic's snapshot; once the jobs
    // exist, `backup.run`'s job and its completion follow.
    let backups = Backups::new(BackupParts {
        env: cfg.env.clone(),
        shared: cfg.backup.clone(),
        setup: cfg.backup_setup.clone(),
        states: state.clone(),
        clock: cfg.clock.clone(),
        events: events.clone(),
        fp: cfg.failpoints.clone(),
    });
    register_backup_tools(registry, &backups);
    // Each workspace opened read-write releases the keys pending there before it serves
    // (Appendix L "The recovery sheet"); those it can't are refused, and tried again.
    {
        let backups = backups.clone();
        hub.set_keys_hook(Arc::new(move |workspace, state| {
            let backups = backups.clone();
            Box::pin(async move { backups.release_pending(&workspace, &state).await })
        }));
    }
    crate::tools::register_backup_snapshot(events, &backups);
    // The integrity pass (OPS-109): its tools here; once the dispatcher and the jobs exist, the
    // calls it hears of, its job and its idle-time steps follow.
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
    register_integrity_tools(registry, &integrity);
    spawn_personal_maintenance(personal);
    (backups, integrity)
}

/// The backup jobs' handlers, which also hear of their jobs' ends.
pub(super) struct BackupJobs {
    pub(super) run: Arc<RunJob>,
    pub(super) restore: Arc<RestoreJob>,
}

/// Registers the handler of each kind of job but the engines', which register their own.
pub(super) fn job_handlers(
    core: Core<'_>,
    jobs: &Arc<Jobs>,
    test_gates: &Arc<TestGates>,
    backups: &Arc<Backups>,
    integrity: &Arc<Integrity>,
) -> BackupJobs {
    if core.cfg.test_tools {
        jobs.register(Arc::new(TestJobHandler::new(test_gates.clone())));
    }
    let run = RunJob::new(backups);
    jobs.register(run.clone());
    let restore = RestoreJob::new(backups);
    jobs.register(restore.clone());
    integrity.set_jobs(jobs);
    jobs.register(IntegrityJob::new(integrity));
    BackupJobs { run, restore }
}

/// The handlers of the picture jobs, each the completion that tidies up after its own, once the
/// engines that draw them are there; and what brings in the pictures of an earlier core's, which has
/// to be set before the first workspace is recovered.
pub(super) fn picture_jobs(core: Core<'_>, jobs: &Arc<Jobs>, engines: &Arc<Engines>) {
    for handler in picture_handlers(&Arc::downgrade(engines)) {
        let handler = Arc::new(handler);
        jobs.register(handler.clone());
        jobs.add_completion(handler);
    }
    let (engines, stop) = (Arc::downgrade(engines), core.lifecycle.drain_token());
    jobs.set_recovered_sink(Arc::new(move |open| {
        rescue::start(&engines, open, stop.clone());
    }));
}

/// The folder of the core executable, where installed apps' `apps\` folder is (APP-061).
fn core_dir() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_default()
}
