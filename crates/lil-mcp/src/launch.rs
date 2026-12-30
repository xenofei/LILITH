//! Starting a stopped suite app for an agent (ARCH-015, APP-065; Appendix G "`lil-mcp`
//! launches"). The core never launches an app (APP-064): its `open_in` and `ui.show` answer
//! `{running, pid, launch_command}`. After such a call, `lil-mcp` starts the app itself when:
//!
//! - the session is `mcp` (the core verified Claude Code as this server's parent, ARCH-047); a
//!   `cli` session, like `lil call`, only returns the launch command;
//! - the result is `ok` with `running: false` and a `launch_command`;
//! - its `exe` is a suite app registered beside the core this session reached: an
//!   `apps\<app>.toml` in the folder of the core's process (`lil_status`'s `core.pid`), which
//!   must be a folder this client trusts (ARCH-027). An external program's registration in
//!   `%APPDATA%\LILITH\apps\` never counts.
//!
//! The arguments are never the core's as given: they are the matched installed registration's
//! own `args`, then `--intent <open|edit|use_as_input>`, `--no-activate` and one
//! `<scheme>:open/<base64url>` URL under this channel's scheme. The core's `args` must be
//! exactly those `args`, `--intent <intent>` and that URL, or nothing is started: an option
//! or path from anywhere else (an external registration naming the suite's exe, say) never
//! reaches the app.
//!
//! The app is started detached and without focus (`SW_SHOWNOACTIVATE`), with `--no-activate`
//! before the URL (the last argument), and the result text gains "Started <app> in the
//! background." (or why it couldn't start). When a check refuses the start ([`Refusal`]: the
//! core's process can't be read, it runs from a folder this client doesn't trust, or its launch
//! command isn't the registered one), the result text says so instead, "Did not start …": the
//! refusal is part of the call's answer, not a background failure. A launch command for a
//! program that isn't a suite app beside the core is not `lil-mcp`'s to start, and adds nothing.
//!
//! The app outlives the session, which Claude Code closes by ending `lil-mcp` with everything
//! below it: `lil-mcp` runs itself as the launcher of [`lil_platform::launch`], which starts the
//! app ([`run_as_launcher`]) and ends (ARCH-019). All the checks above come before that.
//!
//! The core already posted the `agent_activity` toast for the call (APP-065), so `lil-mcp`
//! posts none. The result's JSON is the core's, unchanged.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use lil_platform::launch::{LAUNCH_ARG, run_launcher, spawn_orphan};
use lil_platform::paths::folder_key;
use lil_platform::process::{
    ProcessInspector as _, SpawnRequest, SystemInspector, spawn_no_activate,
};
use lil_protocol::{Outcome, ToolOutput};

use crate::core_link::Linked;

/// The tools whose results may carry a launch command.
const LAUNCHING_TOOLS: [&str; 2] = ["open_in", "ui.show"];

/// The flag that shows the app's window without activating it (Appendix G "Apps").
const NO_ACTIVATE: &str = "--no-activate";

/// How long a start may take: a virus scanner can hold up an app's first start.
const START_WITHIN: Duration = Duration::from_secs(60);

/// The intents a launch URL is opened with (APP-066).
const INTENTS: [&str; 3] = ["open", "edit", "use_as_input"];

/// An app registered in `<core dir>\apps\`.
struct Installed {
    app: String,
    exe: PathBuf,
    args: Vec<String>,
}

/// Why a launch command started nothing (module docs): said in the call's answer
/// ([`Refusal::line`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The core's process can't be read, so where it runs from can't be checked.
    CoreUnreadable,
    /// The core runs from a folder this client doesn't trust (ARCH-027).
    CoreUntrusted,
    /// The exe isn't a suite app registered beside the core: not `lil-mcp`'s to start.
    NotSuiteApp,
    /// The launch command isn't the registered app `app`'s own.
    NotRegisteredCommand { app: String },
    /// The checks passed, but Windows didn't start `app`: `error` says why.
    NotStarted { app: String, error: String },
}

impl Refusal {
    /// The line the call's answer gains; `None` for [`Refusal::NotSuiteApp`], which leaves the
    /// launch command to the agent.
    pub fn line(&self) -> Option<String> {
        match self {
            Refusal::CoreUnreadable => Some(
                "Did not start the app: the core's process couldn't be checked, so where it runs \
                 from is unknown."
                    .to_string(),
            ),
            Refusal::CoreUntrusted => Some(
                "Did not start the app: the core runs from a folder this client doesn't trust."
                    .to_string(),
            ),
            Refusal::NotSuiteApp => None,
            Refusal::NotRegisteredCommand { app } => Some(format!(
                "Did not start {app}: the core's launch command isn't its registered one."
            )),
            Refusal::NotStarted { app, error } => {
                Some(format!("Could not start {app} in the background: {error}."))
            }
        }
    }
}

/// What to start, once checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    /// The registered app's name.
    pub app: String,
    pub exe: PathBuf,
    /// The registration's own arguments, `--intent <intent>`, `--no-activate` and the URL.
    pub args: Vec<String>,
}

/// After `tool` returned `outcome` on `linked`: starts the app when the module docs allow it
/// and returns the line to add to the result text; `None` when there was nothing to start.
pub async fn after_call(
    linked: &Linked,
    tool: &str,
    outcome: &Outcome<ToolOutput>,
) -> Option<String> {
    if !LAUNCHING_TOOLS.contains(&tool) || linked.hello().caller_kind != "mcp" {
        return None;
    }
    let Outcome::Ok(output) = outcome else {
        return None;
    };
    let (exe, args) = launch_command(&output.structured)?;
    let pid = linked.hello().core.pid;
    let trusted = linked.server_dirs.clone();
    let scheme = linked.scheme.clone();
    tokio::task::spawn_blocking(move || launch_line(pid, &trusted, &exe, &args, &scheme))
        .await
        .ok()
        .flatten()
}

/// The checks and the start for the core process `pid`'s launch command `exe` and `args`, as
/// the line the call's answer gains: the start, or why there was none ([`Refusal::line`]).
fn launch_line(
    pid: u32,
    trusted: &[PathBuf],
    exe: &Path,
    args: &[String],
    scheme: &str,
) -> Option<String> {
    match launch(pid, trusted, exe, args, scheme) {
        Ok(app) => Some(format!("Started {app} in the background.")),
        Err(refusal) => refusal.line(),
    }
}

/// [`launch_line`]'s checks and start: the app started, or why none was.
fn launch(
    pid: u32,
    trusted: &[PathBuf],
    exe: &Path,
    args: &[String],
    scheme: &str,
) -> Result<String, Refusal> {
    let launch = core_dir(pid, trusted).and_then(|dir| checked(&dir, exe, args, scheme))?;
    match launcher(&launch).and_then(|req| start(&req)) {
        Ok(pid) => {
            tracing::info!(app = %launch.app, pid, "started a suite app without focus for an agent");
            Ok(launch.app)
        }
        Err(e) => {
            tracing::warn!(answered = true, app = %launch.app, error = %e, "a suite app could not be started");
            Err(Refusal::NotStarted {
                app: launch.app,
                error: e.to_string(),
            })
        }
    }
}

/// This program as the launcher that starts `launch` ([`run_as_launcher`]).
fn launcher(launch: &Launch) -> io::Result<SpawnRequest> {
    let mut args = vec![
        OsString::from(LAUNCH_ARG),
        launch.exe.clone().into_os_string(),
    ];
    args.extend(launch.args.iter().map(OsString::from));
    Ok(SpawnRequest {
        exe: std::env::current_exe()?,
        args,
        extra_env: Vec::new(),
        remove_env: Vec::new(),
    })
}

/// Runs `launcher`; the pid of the app it started.
fn start(launcher: &SpawnRequest) -> io::Result<u32> {
    let app = spawn_orphan(launcher, START_WITHIN)?;
    // An app that hands over to a running one ends with 0. Anything else is a launcher that never
    // ran, whose own handle this is, or an app that failed at once.
    match app.exit_code()? {
        None | Some(0) => Ok(app.pid()),
        Some(code) => Err(io::Error::other(format!(
            "it ended at once with exit code {code}"
        ))),
    }
}

/// `lil-mcp --launch <exe> <arguments>`, `args` being what follows `--launch`: starts `exe`
/// detached and without focus, for the `lil-mcp` that has checked it ([`launch`]).
pub fn run_as_launcher(mut args: impl Iterator<Item = OsString>) {
    let Some(exe) = args.next().map(PathBuf::from) else {
        eprintln!("lil-mcp: {LAUNCH_ARG} needs a program to start");
        std::process::exit(2);
    };
    let args: Vec<String> = args.map(|a| a.to_string_lossy().into_owned()).collect();
    run_launcher(|| spawn_no_activate(&exe, &args));
}

/// The `launch_command` of a result with `running: false`.
fn launch_command(structured: &serde_json::Value) -> Option<(PathBuf, Vec<String>)> {
    if structured["running"] != false {
        return None;
    }
    let command = &structured["launch_command"];
    let exe = PathBuf::from(command["exe"].as_str()?);
    let args = command["args"]
        .as_array()?
        .iter()
        .map(|a| a.as_str().map(str::to_string))
        .collect::<Option<Vec<String>>>()?;
    Some((exe, args))
}

/// The folder of the core process `pid`, when it is one of the folders this client trusts; else
/// why not, which the call's answer says.
fn core_dir(pid: u32, trusted: &[PathBuf]) -> Result<PathBuf, Refusal> {
    let image = match SystemInspector.inspect(pid) {
        Ok(info) => info.image,
        Err(e) => {
            tracing::warn!(answered = true, pid, error = %e, "the core's process can't be read; nothing is started");
            return Err(Refusal::CoreUnreadable);
        }
    };
    let dir = image.parent().ok_or(Refusal::CoreUnreadable)?.to_path_buf();
    let key = folder_key(&dir);
    if trusted.iter().any(|t| folder_key(t) == key) {
        Ok(dir)
    } else {
        tracing::warn!(answered = true, dir = %dir.display(), "the core runs from a folder this client doesn't trust; nothing is started");
        Err(Refusal::CoreUntrusted)
    }
}

/// What to start for the core's `exe` and `args`, when `exe` is an app registered in
/// `<core_dir>\apps\` and `args` are its registered `args`, `--intent <intent>` and one
/// `<scheme>:open/` URL (module docs); else why not. The launched arguments are built from the
/// registration, never copied from `args`.
pub fn checked(
    core_dir: &Path,
    exe: &Path,
    args: &[String],
    scheme: &str,
) -> Result<Launch, Refusal> {
    let wanted = folder_key(exe);
    let installed = installed_apps(core_dir)
        .into_iter()
        .find(|reg| folder_key(&reg.exe) == wanted)
        .ok_or(Refusal::NotSuiteApp)?;
    let not_registered = || Refusal::NotRegisteredCommand {
        app: installed.app.clone(),
    };
    let split = args.len().checked_sub(3).ok_or_else(not_registered)?;
    let (registered, tail) = args.split_at(split);
    let [flag, intent, url] = tail else {
        return Err(not_registered());
    };
    let intent = INTENTS.iter().find(|i| **i == intent.as_str());
    let (Some(intent), true, true, true) = (
        intent,
        flag == "--intent",
        registered == installed.args.as_slice(),
        open_url(url, scheme),
    ) else {
        // Only the shape: an argument can be a path or a ref (an `open/` payload).
        tracing::warn!(answered = true, app = %installed.app, args = args.len(), "the core's launch command is not the app's registered one; nothing is started");
        return Err(not_registered());
    };
    let mut launched = installed.args;
    launched.extend(
        ["--intent", intent, NO_ACTIVATE, url.as_str()]
            .into_iter()
            .map(str::to_string),
    );
    Ok(Launch {
        app: installed.app,
        exe: installed.exe,
        args: launched,
    })
}

/// Whether `url` is `<scheme>:open/` and a non-empty base64url payload.
fn open_url(url: &str, scheme: &str) -> bool {
    url.strip_prefix(scheme)
        .and_then(|rest| rest.strip_prefix(":open/"))
        .is_some_and(|payload| {
            !payload.is_empty()
                && payload
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

/// Each `apps\*.toml` in `core_dir` that parses; a relative `exe` is beside the core, as the
/// core reads it.
fn installed_apps(core_dir: &Path) -> Vec<Installed> {
    let Ok(entries) = std::fs::read_dir(core_dir.join("apps")) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("toml"))
        })
        .filter_map(|file| {
            let table: toml::Table = std::fs::read_to_string(&file).ok()?.parse().ok()?;
            let app = table.get("app")?.as_str()?.to_string();
            let exe = PathBuf::from(table.get("exe")?.as_str()?);
            let exe = if exe.is_absolute() {
                exe
            } else {
                core_dir.join(exe)
            };
            let args = match table.get("args") {
                None => Vec::new(),
                Some(list) => list
                    .as_array()?
                    .iter()
                    .map(|a| a.as_str().map(str::to_string))
                    .collect::<Option<Vec<String>>>()?,
            };
            Some(Installed { app, exe, args })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: ARCH-015, APP-065
    fn only_an_exe_registered_beside_the_core_is_launched() {
        let env = lil_testkit::TestEnv::new();
        let dir = env.root().join("bin");
        let apps = dir.join("apps");
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::write(
            apps.join("image.toml"),
            "app = \"image\"\nexe = 'lil-image.exe'\nargs = [\"--from-shell\"]\n",
        )
        .unwrap();
        std::fs::write(apps.join("broken.toml"), "app = [").unwrap();
        let scheme = "lil-test-x";
        let url = "lil-test-x:open/YQ";
        let args: Vec<String> = ["--from-shell", "--intent", "open", url]
            .map(str::to_string)
            .to_vec();

        let launch = checked(&dir, &dir.join("LIL-IMAGE.EXE"), &args, scheme).unwrap();
        assert_eq!(launch.app, "image");
        assert_eq!(launch.exe, dir.join("lil-image.exe"));
        assert_eq!(
            launch.args,
            ["--from-shell", "--intent", "open", "--no-activate", url]
        );
        assert_eq!(
            checked(&dir, &dir.join("other.exe"), &args, scheme),
            Err(Refusal::NotSuiteApp)
        );
        let nowhere = dir.join("nowhere");
        assert_eq!(
            checked(&nowhere, &dir.join("lil-image.exe"), &args, scheme),
            Err(Refusal::NotSuiteApp)
        );
    }

    /// Only the registration's own `args`, `--intent <intent>` and one `open/` URL of this channel
    /// are ever launched; a launch command with anything else starts nothing.
    #[test] // spec: ARCH-015, APP-065
    fn a_launch_command_beyond_the_registration_starts_nothing() {
        let env = lil_testkit::TestEnv::new();
        let dir = env.root().join("bin");
        std::fs::create_dir_all(dir.join("apps")).unwrap();
        std::fs::write(
            dir.join("apps").join("image.toml"),
            "app = \"image\"\nexe = 'lil-image.exe'\n",
        )
        .unwrap();
        let exe = dir.join("lil-image.exe");
        let scheme = "lil-test-x";
        let s = |a: &[&str]| -> Vec<String> { a.iter().map(|x| x.to_string()).collect() };
        let url = "lil-test-x:open/YQ";
        for args in [
            // An external registration naming the suite's exe, with a Qt option.
            s(&["-platformpluginpath", r"C:\x", "--intent", "open", url]),
            s(&["--confirm", "--intent", "open", url]),
            s(&["--intent", "open", url, "extra"]),
            s(&["--intent", "delete", url]),
            s(&["--intnt", "open", url]),
            s(&["--intent", "open", "lil:open/YQ"]),
            s(&["--intent", "open", "lil-test-x:open/"]),
            s(&["--intent", "open", "lil-test-x:open/YQ==x"]),
            s(&["--intent", "open", "lil-test-x:open/a b"]),
            s(&["--intent", "open", r"C:\a.png"]),
            s(&["open", url]),
            Vec::new(),
        ] {
            let refused = checked(&dir, &exe, &args, scheme);
            assert_eq!(
                refused,
                Err(Refusal::NotRegisteredCommand {
                    app: "image".into()
                }),
                "{args:?}"
            );
        }
        for intent in ["open", "edit", "use_as_input"] {
            let args = s(&["--intent", intent, "lil-test-x:open/YQ-_9"]);
            assert!(checked(&dir, &exe, &args, scheme).is_ok(), "{intent}");
        }
    }

    /// A launcher that never ran, or an app that failed at once, is no start.
    #[test] // spec: ARCH-015, ARCH-019
    fn a_start_that_fails_at_once_is_not_called_a_start() {
        let cmd = |line: &str| SpawnRequest {
            exe: PathBuf::from(std::env::var_os("ComSpec").expect("%ComSpec% is set")),
            args: ["/d", "/c", line].map(OsString::from).to_vec(),
            extra_env: Vec::new(),
            remove_env: Vec::new(),
        };
        let failed = start(&cmd("exit 7")).unwrap_err();
        assert_eq!(failed.to_string(), "it ended at once with exit code 7");
        let missing = start(&cmd("echo error 2")).unwrap_err();
        assert_eq!(missing.raw_os_error(), Some(2));
    }

    /// Each refusal of a launch is part of the call's answer: the line the result text gains
    /// says what happened, and never that something started in the background. A program that
    /// isn't a suite app adds nothing.
    #[test] // spec: ARCH-015, ARCH-027, QA-106
    fn each_refusal_is_said_in_the_answer() {
        let env = lil_testkit::TestEnv::new();
        let dir = env.root().join("bin");
        std::fs::create_dir_all(dir.join("apps")).unwrap();
        std::fs::write(
            dir.join("apps").join("image.toml"),
            "app = \"image\"\nexe = 'lil-image.exe'\n",
        )
        .unwrap();
        let exe = dir.join("lil-image.exe");
        let args: Vec<String> = ["--intent", "open", "lil-test-x:open/YQ"]
            .map(str::to_string)
            .to_vec();
        // This process stands for the core: readable, from a folder not trusted.
        let me = std::process::id();
        let untrusted = launch_line(me, &[], &exe, &args, "lil-test-x").expect("a line");
        assert_eq!(
            untrusted,
            "Did not start the app: the core runs from a folder this client doesn't trust."
        );
        // A process that isn't there can't be read.
        let gone = launch_line(u32::MAX - 1, &[], &exe, &args, "lil-test-x").expect("a line");
        assert!(gone.starts_with("Did not start the app: "), "{gone}");
        assert_eq!(
            core_dir(u32::MAX - 1, &[]),
            Err(Refusal::CoreUnreadable),
            "{gone}"
        );
        // Not the registered command, and a program that isn't a suite app.
        let wrong = checked(&dir, &exe, &args[1..], "lil-test-x").unwrap_err();
        assert_eq!(
            wrong.line().as_deref(),
            Some("Did not start image: the core's launch command isn't its registered one.")
        );
        let other = checked(&dir, &dir.join("viewer.exe"), &args, "lil-test-x").unwrap_err();
        assert_eq!(other.line(), None);
        for line in [untrusted, gone, wrong.line().unwrap()] {
            assert!(!line.contains("in the background"), "{line}");
        }
        // Checked, and Windows didn't start it.
        let failed = Refusal::NotStarted {
            app: "image".into(),
            error: "access denied".into(),
        };
        assert_eq!(
            failed.line().as_deref(),
            Some("Could not start image in the background: access denied.")
        );
    }

    #[test] // spec: ARCH-015
    fn only_a_stopped_app_with_a_launch_command_is_started() {
        let stopped = serde_json::json!({"running": false, "pid": null,
            "launch_command": {"exe": r"C:\x\lil-image.exe", "args": ["--intent", "open", "u"]}});
        let (exe, args) = launch_command(&stopped).unwrap();
        assert_eq!(exe, PathBuf::from(r"C:\x\lil-image.exe"));
        assert_eq!(args, ["--intent", "open", "u"]);
        let running = serde_json::json!({"running": true, "pid": 5, "launch_command": null});
        assert!(launch_command(&running).is_none());
        let odd =
            serde_json::json!({"running": false, "launch_command": {"exe": "x", "args": [1]}});
        assert!(launch_command(&odd).is_none());
    }
}
