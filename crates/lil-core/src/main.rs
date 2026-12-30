//! The `lil-core` binary. A Windows-subsystem executable: starting it opens no console window
//! (ARCH-005).
//!
//! Startup order: the process environment, then the pipe claim (a core that loses it exits 3
//! having touched nothing, not even its log), then the log, then the suite `state.db` (a newer
//! one exits 6, a damaged one 5, one with a hot rollback journal 7, any other failure 2;
//! nothing on disk is changed and the pipe is released first), then serving until the core
//! shuts down (ARCH-021). Startup failures exit with [`CoreExit::code`]; a shutdown exits with
//! its report's code: 4 after a fatal error (a state actor that died, a pipe instance that
//! could not be created, a test parent that cannot be watched), else 0.
//!
//! `lil-core --launch` does none of this: it is the launcher that starts the core for a client
//! and ends, so that the core isn't the client's child (ARCH-019, [`lil_platform::launch`]).

#![cfg_attr(not(test), windows_subsystem = "windows")]

use std::process::ExitCode;
use std::time::Duration;

use lil_core::{CoreConfig, CoreExit, claim_pipe, start_claimed};
use lil_platform::Env;
use lil_platform::launch::{LAUNCH_ARG, run_launcher};
use lil_platform::process::{SpawnRequest, spawn_detached};

fn main() -> ExitCode {
    if std::env::args_os().nth(1).is_some_and(|a| a == LAUNCH_ARG) {
        return launch();
    }
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(exit) => {
            tracing::error!(code = exit.code(), reason = %exit, "core exiting");
            ExitCode::from(exit.code())
        }
    }
}

/// `lil-core --launch`: starts this same executable as the core, with this environment.
fn launch() -> ExitCode {
    let Ok(exe) = std::env::current_exe() else {
        return ExitCode::from(CoreExit::Startup(String::new()).code());
    };
    run_launcher(|| {
        spawn_detached(&SpawnRequest {
            exe,
            args: Vec::new(),
            extra_env: Vec::new(),
            remove_env: Vec::new(),
        })
    });
    ExitCode::SUCCESS
}

/// How long the runtime waits, after the core has stopped, for blocking threads still
/// running (a thumbnail read stuck past its deadline): such threads are left behind rather
/// than keeping the process alive (APP-038).
const SHUTDOWN_GRACE: Duration = Duration::from_secs(3);

fn run() -> Result<u8, CoreExit> {
    let env = Env::from_process().map_err(|e| CoreExit::Startup(e.to_string()))?;
    let cfg = CoreConfig::for_env(env).map_err(|e| CoreExit::Startup(e.to_string()))?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| CoreExit::Startup(format!("cannot build the runtime: {e}")))?;
    let result = rt.block_on(async {
        let listener = claim_pipe(&cfg.env.pipe_name())?;
        init_logs(&cfg.env)?;
        let report = start_claimed(cfg, listener).await?.wait().await;
        Ok(report.exit_code())
    });
    rt.shutdown_timeout(SHUTDOWN_GRACE);
    result
}

/// The shared log setup (ARCH-117, ARCH-119; P4a-R20): JSON lines to
/// `logs_dir\lil-core.<YYYY-MM-DD>.log`, a file a day, 14 kept, a day's file stopped at 64 MiB
/// with one `log_capped` line, and a panic hook that logs the panic's text (`panic`) and
/// location before the default hook runs. The hook's line is logged in the panicking task's
/// span, so a tool's panic carries the call's `trace_id`.
fn init_logs(env: &Env) -> Result<(), CoreExit> {
    // The log of before plan 4a, `core.<date>.log`, goes once it is 14 days old.
    lil_platform::logs::prune_retired(&env.logs_dir(), "core");
    // The guard holds nothing: logging lasts for the process.
    lil_platform::logs::init(env, "lil-core")
        .map(drop)
        .map_err(|e| {
            CoreExit::Startup(format!(
                "cannot start logging to {}: {e}",
                env.logs_dir().display()
            ))
        })
}
