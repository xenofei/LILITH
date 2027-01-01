//! The core's start, phase by phase, once its pipe is claimed.
//!
//! The order of the phases is the order of their side effects, and it counts: see the comments
//! in [`start_serving_unboxed`] and the parent module's docs.

use std::sync::Arc;

use futures_util::future::BoxFuture;

use super::asset_use::ServerAssetUse;
use super::open::{Opened, open_stores, start_telemetry, test_start_gate};
use super::shutdown::{Supervised, set_blockers_and_steps, supervise};
use super::suite_settings::preempt_agent_batches;
use super::{RunningCore, diagnostics, jobs, notices, recover, register, serve, watch};
use crate::config::{CoreConfig, CoreExit};
use crate::confirm::AgentConfirm;
use crate::desktop::DesktopWatch;
use crate::diagnostics::envrecord::CORE_START;
use crate::events::EventBus;
use crate::lifecycle::Lifecycle;
use crate::meter::MeterSettle;
use crate::state::{OnFatal, StateRegistry};
use crate::telemetry::{self, Telemetry};
use crate::tools::{Dispatcher, PipelineHooks, ToolEstimates};
use crate::transport::Listener;
use crate::workspace::WorkspaceHub;

/// What every phase of the start may use.
#[derive(Clone, Copy)]
pub(super) struct Core<'a> {
    pub(super) cfg: &'a CoreConfig,
    pub(super) pipe: &'a str,
    pub(super) lifecycle: &'a Arc<Lifecycle>,
    pub(super) events: &'a Arc<EventBus>,
    pub(super) state: &'a Arc<StateRegistry>,
    pub(super) hub: &'a Arc<WorkspaceHub>,
    pub(super) telemetry: &'a Arc<Telemetry>,
}

/// The rest of [`start_claimed`](super::start_claimed), in the core start's span. Boxed: its body
/// is large, and a plain `fn` compiles it here once instead of again in the binary that awaits it.
pub(super) fn start_serving(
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
    let Opened {
        state,
        test_gates,
        diagnostics_store,
        undone_known_since,
        hub,
    } = match open_stores(&cfg, &events, on_fatal) {
        Ok(opened) => opened,
        Err(exit) => {
            drop(listener);
            return Err(exit);
        }
    };
    let telemetry = start_telemetry(&cfg, &events).await;
    telemetry::register_snapshot(&events, &telemetry);
    let core = Core {
        cfg: &cfg,
        pipe: &pipe,
        lifecycle: &lifecycle,
        events: &events,
        state: &state,
        hub: &hub,
        telemetry: &telemetry,
    };

    // The modules and their tools.
    let (mut registry, modules) = register::modules(core, &test_gates);
    let (diagnostics, claims) =
        register::diagnostics(core, &mut registry, &modules, diagnostics_store, &core_run);
    let desktop = register::desktop(core, &mut registry);
    // The fullscreen poll (CORE-160, APP-146), shared by the auto-pause and the quiet mode.
    let desktop_watch = DesktopWatch::start(
        desktop.desktop.clone(),
        cfg.clock.clone(),
        cfg.desktop_poll.unwrap_or(crate::desktop::POLL_EVERY),
        events.clone(),
        desktop.ui_apps.clone(),
    );
    let notifier = notices::start_notifier(core, &desktop, &desktop_watch).await;
    modules.interchange.set_notifier(notifier.clone());
    diagnostics::set_toasts(&diagnostics, &notifier);
    let confirm = notices::load_confirmations(core, &notifier, &modules.caps).await;
    let display = {
        let caps = modules.caps.clone();
        Arc::new(move || caps.display_currency())
    };
    let hooks = PipelineHooks {
        estimate: Arc::new(ToolEstimates::new(display)),
        confirm: AgentConfirm::new(confirm.clone()),
        reserve: modules.caps.clone(),
        meter: Arc::new(MeterSettle::new(modules.meter.clone()).with_caps(modules.caps.clone())),
        ..PipelineHooks::plan2()
    };
    let (backups, integrity) = register::libraries(core, &mut registry, &modules.engine_slot);

    // The dispatcher, and what needs its jobs.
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
    diagnostics::connect_fixes(
        core,
        &diagnostics,
        &confirm,
        &jobs,
        &modules.asset_services,
        claims,
        undone_known_since,
    )
    .await;
    // `asset.trash`'s in-use check (P4b-R32), right after the jobs exist: until now its slot was
    // empty, and an empty slot refuses (fail closed).
    let _ = modules
        .asset_services
        .asset_use
        .set(Arc::new(ServerAssetUse {
            holds: modules.holds.clone(),
        }));
    notices::follow_jobs(core, &notifier, &jobs).await;
    jobs::set_estimator(core, &jobs, &modules.caps);
    let backup_jobs = register::job_handlers(core, &jobs, &test_gates, &backups, &integrity);
    jobs.set_preempt_agent_batches(preempt_agent_batches(&cfg.env, &events.diagnostics_sink()));
    // The stall rule (ARCH-072): checked every 5 s while the core serves.
    jobs.set_stall_after(cfg.stall_after);
    jobs.spawn_stall_check(lifecycle.drain_token());
    let engines = jobs::start_engines(core, &jobs, &modules).await;
    register::picture_jobs(core, &jobs, &engines);
    diagnostics::record_environment(core, &diagnostics, &core_run);
    jobs::start_inbox(core, &modules.inbox, &engines);
    let models = jobs::set_admission(core, &jobs, &engines);
    // Completions (Meter, then Caps) and the reservation hand-over are set before the recovery:
    // it runs the completions of jobs that never started.
    jobs.add_completion(modules.meter.clone());
    jobs.add_completion(modules.caps.clone());
    // A job's final failure is a recent error.
    jobs.add_completion(diagnostics.clone());
    diagnostics::set_detectors(core, &diagnostics, &jobs, &engines, models.clone());
    // A backup run that ended without running lets the backup lock go.
    jobs.add_completion(backup_jobs.run);
    jobs.add_completion(backup_jobs.restore);
    jobs.set_reservations(modules.caps.clone());
    recover::recover_suite(&events, &modules.caps, &modules.meter, &jobs).await;
    let desktop_tasks =
        set_blockers_and_steps(core, &jobs, &desktop, &desktop_watch, &engines, &confirm);

    // From here the core serves.
    let tools_dispatcher = dispatcher.clone();
    let router = serve::router(
        core,
        dispatcher,
        &modules,
        &confirm,
        &desktop,
        &backups,
        &diagnostics,
    );
    let (stop, serving) = serve::serve(core, listener, router, &backups).await;
    recover::open_default_workspace(core, &jobs, &modules, &confirm, models);
    let (helpers, session_end) = watch::start_watches(
        core,
        &integrity,
        &modules.thumbs,
        &confirm,
        &diagnostics,
        &desktop_watch,
    );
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
        desktop_tasks,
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
        desktop_settings: desktop.settings,
        ui_apps: desktop.ui_apps,
        notifier,
        dispatcher: tools_dispatcher,
        diagnostics: diagnostics_held,
        shutdown,
    })
}
