//! What the core opens before it builds its modules: the test channels' start gate, the suite
//! `state.db` and the hardware telemetry.

use std::sync::Arc;
use std::time::Duration;

use lil_platform::Env;
use lil_protocol::codes;
use serde_json::Value;

use super::suite_settings::power_settings;
use crate::config::{CoreConfig, CoreExit};
use crate::events::{DiagnosticsSink, EventBus, Op, PlaceComponent};
use crate::state::{OnFatal, StateError, StateRegistry};
use crate::telemetry::{HwSources, Telemetry, TickMode};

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
pub(super) fn used_before(env: &Env) -> bool {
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
pub(super) fn open_suite_state(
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
