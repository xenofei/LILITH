//! What the core opens before it builds its modules: the test channels' start gate, the suite
//! `state.db`, the diagnostics store, the workspace hub and the hardware telemetry.

use std::sync::Arc;
use std::time::Duration;

use lil_platform::Env;
use lil_protocol::codes;
use serde_json::Value;

use super::suite_settings::power_settings;
use crate::config::{CoreConfig, CoreExit};
use crate::diagnostics::{STORE_FILE, Store};
use crate::events::{DiagnosticsSink, EventBus, Op, PlaceComponent};
use crate::state::{OnFatal, StateError, StateRegistry};
use crate::telemetry::{HwSources, Telemetry, TickMode};
use crate::tools::TestGates;
use crate::workspace::WorkspaceHub;

/// What [`open_stores`] opened, in its order.
pub(super) struct Opened {
    pub(super) state: Arc<StateRegistry>,
    pub(super) test_gates: Arc<TestGates>,
    pub(super) diagnostics_store: Store,
    /// When this start replaced the diagnostics store, if it did ([`Store::replaced_at`]).
    pub(super) undone_known_since: Option<i64>,
    pub(super) hub: Arc<WorkspaceHub>,
}

/// Opens the suite `state.db`, then the diagnostics store, and makes the workspace hub on them.
///
/// # Errors
/// The suite `state.db` doesn't open ([`open_suite_state`]); nothing else is opened then.
pub(super) fn open_stores(
    cfg: &CoreConfig,
    events: &Arc<EventBus>,
    on_fatal: OnFatal,
) -> Result<Opened, CoreExit> {
    // Every start makes the suite `state.db` before the diagnostics store.
    let used_before = used_before(&cfg.env);
    let state = Arc::new(open_suite_state(
        &cfg.env,
        on_fatal,
        events.diagnostics_sink(),
    )?);
    let test_gates = Arc::new(TestGates::new());
    // The diagnostics store (QA-105), opened with the bus so the event log keeps every event
    // this core publishes but APP-134's leave-outs (QA-106; the store's sink leaves them out).
    let diagnostics_store = Store::open_after(
        &cfg.env.local_dir().join(STORE_FILE),
        cfg.clock.clone(),
        used_before,
    );
    let undone_known_since = diagnostics_store.replaced_at();
    // Every event is kept redacted, its paths cut, from the first (Appendix M "App reports").
    diagnostics_store.set_event_scrub(crate::diagnostics::event_scrub(cfg.env.clone()));
    events.set_sink(diagnostics_store.event_sink());
    let hub = WorkspaceHub::new(
        cfg.env.clone(),
        state.clone(),
        events.clone(),
        cfg.clock.clone(),
        cfg.ids.clone(),
        cfg.failpoints.clone(),
        cfg.probe.clone(),
        cfg.watch.clone(),
    );
    // The live topics' snapshots (ARCH-044): `asset:` and `project:`.
    crate::tools::register_snapshots(events, &hub);
    // A deleted asset's pick log copies go when maintenance purges it (CORE-176).
    crate::tools::pick_log::register_purge_hook(&hub);
    Ok(Opened {
        state,
        test_gates,
        diagnostics_store,
        undone_known_since,
        hub,
    })
}

/// Starts the hardware telemetry (CORE-059): this machine's hardware sampled once a second, or,
/// on a test channel, the fake hardware script `LIL_TEST_FAKE_HW` names (none: no hardware at
/// all) advanced only by `test.hw_tick`. A test never reads real hardware counters (QA-038).
pub(super) async fn start_telemetry(cfg: &CoreConfig, events: &Arc<EventBus>) -> Arc<Telemetry> {
    let (env, clock, events) = (cfg.env.clone(), cfg.clock.clone(), events.clone());
    let (test, fake) = (cfg.test_tools, cfg.fake_hw.clone());
    let sink = events.diagnostics_sink();
    // The sources block (NVML, DXGI, PDH), and so does opening `telemetry.db`.
    tokio::task::spawn_blocking(move || {
        let (src, mode) = if test {
            let fake = fake.and_then(|path| match lil_platform::hw_fake::sources_from_file(&path) {
                Ok(sources) => {
                    sink.passed(
                        &codes::STORE_FILE_UNUSABLE,
                        PlaceComponent::File,
                        &path.to_string_lossy(),
                        Op::of("server.read_fake_hardware"),
                    );
                    Some(HwSources::from_fake(sources))
                }
                Err(e) => {
                    tracing::error!(path = %path.display(), error = %e, "the fake hardware script can't be read; the core samples no hardware");
                    sink.report(
                        &codes::STORE_FILE_UNUSABLE,
                        PlaceComponent::File,
                        &path.to_string_lossy(),
                        Op::of("server.read_fake_hardware"),
                        &format!("The fake hardware script can't be read, so the core samples no hardware: {e}"),
                        Value::Null,
                    );
                    None
                }
            });
            (fake.unwrap_or_else(HwSources::none), TickMode::Manual)
        } else {
            (HwSources::real(), TickMode::Real)
        };
        let telemetry = Telemetry::start(
            src,
            env.local_dir().join("telemetry.db"),
            clock,
            power_settings(&env, &sink),
            events,
            mode,
        );
        if mode == TickMode::Real {
            telemetry.set_gpu_opener(Box::new(lil_platform::hw::nvml_gpu));
        }
        telemetry
    })
    .await
    .expect("starting the telemetry does not panic")
}

/// Test channels only ([`crate::config::ENV_TEST_START_GATE`]): its pipe claimed and its suite
/// `state.db` not yet opened, the core makes `<gate>.reached` and waits until `<gate>` exists,
/// so a test holds a core mid-start. Elsewhere nothing.
pub(super) async fn test_start_gate(env: &Env) {
    if !matches!(env.channel(), lil_platform::Channel::Test(_)) {
        return;
    }
    let Some(gate) = std::env::var_os(crate::config::ENV_TEST_START_GATE).filter(|g| !g.is_empty())
    else {
        return;
    };
    let gate = std::path::PathBuf::from(gate);
    let mut reached = gate.clone().into_os_string();
    reached.push(".reached");
    let _ = crate::store::fsops::write_new_file(
        &std::path::PathBuf::from(reached),
        "start-gate.tmp",
        b"",
        &crate::store::FailPoints::none(),
    );
    while !gate.exists() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Whether the suite ran on this PC before this start: its `state.db` is there, or `suite.toml`,
/// which is in another folder, holds the id a core records for each workspace it opens. What
/// can't be told counts as used, so no earlier record is taken for one that never was.
fn used_before(env: &Env) -> bool {
    if env.suite_state_db().try_exists().unwrap_or(true) {
        return true;
    }
    match env.read_suite_toml() {
        Ok(text) => lil_schema::SuiteToml::parse(&text).map_or(true, |suite| {
            suite.workspaces.iter().any(|w| w.id().is_some())
        }),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Opens the suite `state.db` and maps its failures to the core's exit codes (5, 6, 7 or 2),
/// logging each with the path. Its databases report on `diagnostics`.
fn open_suite_state(
    env: &Env,
    on_fatal: OnFatal,
    diagnostics: DiagnosticsSink,
) -> Result<StateRegistry, CoreExit> {
    let path = env.suite_state_db();
    StateRegistry::open_reporting(env, on_fatal, diagnostics).map_err(|e| match e {
        StateError::TooNew { found, known } => {
            tracing::error!(
                path = %path.display(),
                found,
                known,
                "the suite state.db is from a newer version of LILITH; nothing was changed"
            );
            CoreExit::StateTooNew(path)
        }
        StateError::Corrupt(why) => {
            tracing::error!(
                path = %path.display(),
                why,
                "the suite state.db is damaged; nothing was changed"
            );
            CoreExit::StateDamaged(path)
        }
        StateError::HotJournal => {
            tracing::error!(
                path = %path.display(),
                "the suite state.db has a hot rollback journal (a crash mid-write); nothing was changed"
            );
            CoreExit::StateHotJournal(path)
        }
        other => {
            tracing::error!(path = %path.display(), error = %other, "cannot open the suite state.db");
            CoreExit::Startup(format!(
                "cannot open the state database {}: {other}",
                path.display()
            ))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Earlier use shows in the local folder or in `suite.toml`, which is in another one; a
    /// `suite.toml` that can't be read counts as a sign of it.
    #[test] // spec: QA-105
    fn earlier_use_shows_in_either_folder() {
        let entry = "[[workspaces]]\npath = 'C:\\Users\\Fake\\ws'\n";
        let opened = format!("{entry}id = '0123456789abcdef'\n");
        for (text, used) in [
            (None, false),
            (Some(entry), false),
            (Some(opened.as_str()), true),
            (Some("default_workspace = ["), true),
        ] {
            let env = lil_testkit::TestEnv::new();
            if let Some(text) = text {
                lil_testkit::files::write_file(&env.env.suite_toml(), text.as_bytes());
            }
            assert_eq!(used_before(&env.env), used, "{text:?}");
        }
        let env = lil_testkit::TestEnv::new();
        lil_testkit::files::write_file(&env.env.suite_state_db(), b"");
        assert!(used_before(&env.env));
    }
}
