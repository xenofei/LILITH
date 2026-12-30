//! The `lil` user commands over `lil-client` (ARCH-016, ARCH-018, ARCH-030): `status`, `call`,
//! `events --follow`, `core stop`, `workspace init|use`, `notify`, `note`, `doctor`, `confirm-window` and `test --real`. Spec Appendix D, "The `lil` user
//! commands", and Appendices E and F, "The `lil` commands this plan adds", are the contract for
//! their flags, output and exit codes. `hook` runs the Claude Code plugin's hooks. `backup
//! status|run|list|restore|reconnect` are Appendix L's "`lil backup`", and `backup
//! password-command` is restic's.
//!
//! Every command builds its [`ClientConfig`] for the process's channel as a `cli` caller
//! ([`config`]). `status`, `call` and `events` name the workspace the `cli` chain resolves
//! (ARCH-030); `core stop` and `workspace init|use` name none, and `doctor` names the default
//! workspace it read itself, so a broken workspace registry never stops them.
//!
//! A workspace found from the current folder that the core can't use (not registered in
//! `suite.toml`, or registered but not the default) stops `call` and `events` with a plain
//! message naming the folder; `status` warns once on stderr and shows the status without a
//! workspace ([`connect`]), as it does for any workspace the chain can't name while a core runs.
//! One named by `--workspace` is told which workspace the core serves, never to become the
//! default (Appendix E).
//!
//! A [`ClientError`] (about 250 bytes) never crosses a function boundary here: each command
//! maps it where it occurs to its plain message on stderr and exit code 2 ([`cannot_run`]).

mod backup;
mod call;
mod confirm_window;
mod core;
mod doctor;
mod events;
mod hook;
mod hook_patterns;
mod note;
mod notify;
mod status;
mod test_real;
mod workspace;

use std::fmt::Display;
use std::io::{self, Write as _};
use std::path::PathBuf;

use lil_client::blocking::BlockingClient;
use lil_client::{
    ClientConfig, ClientError, ResolvedWorkspace, StartPolicy, WorkspaceOrigin, WorkspaceSource,
    registered_default, resolve_workspace, serves_only_default,
};
use lil_platform::Env;
use lil_protocol::codes::WORKSPACE_UNSUPPORTED;
use lil_protocol::{CallerKind, NO_WORKSPACE};

/// The call or command succeeded.
pub const EXIT_OK: i32 = 0;
/// The call returned an `error` result.
pub const EXIT_ERROR_RESULT: i32 = 1;
/// `lil` could not run the command (usage, connection, untrusted core, start failure); the
/// reason is on stderr.
pub const EXIT_CANNOT_RUN: i32 = 2;
/// `lil status --no-start` found no core.
pub const EXIT_NOT_RUNNING: i32 = 3;
/// The call returned `pending_confirmation`.
pub const EXIT_PENDING: i32 = 4;

#[derive(Debug, clap::Args)]
pub struct GlobalArgs {
    /// The workspace folder to use (it must contain lilith.yaml).
    #[arg(long, global = true, value_name = "PATH")]
    pub workspace: Option<PathBuf>,
    /// Never wait for a person: a call that needs confirming fails instead.
    #[arg(long, global = true)]
    pub non_interactive: bool,
    /// Never start the core: without one, `status` exits 3 and every other command does
    /// nothing and exits 0.
    #[arg(long, global = true)]
    pub no_start: bool,
}

impl GlobalArgs {
    /// Whether any of the flags was given. `lil dev` takes none of them: they are `global`, so
    /// clap would accept them after a dev command, and `main` refuses them there.
    pub fn any_set(&self) -> bool {
        self.workspace.is_some() || self.non_interactive || self.no_start
    }
}

#[derive(Debug, clap::Subcommand)]
pub enum UserCommand {
    /// Show whether the core is running, and its pipe, protocol, build and workspace.
    Status {
        /// Print `{"running":true,"hello":{...}}` or `{"running":false}`.
        #[arg(long)]
        json: bool,
    },
    /// Call a core tool: lil call <tool> [<JSON object> | -]. Prints the result as JSON.
    Call {
        /// The tool's name, for example `test.echo`.
        tool: String,
        /// The arguments as a JSON object (default `{}`); `-` reads them from stdin.
        args: Option<String>,
        /// Retry an earlier call: the tool runs once per key.
        #[arg(long)]
        idempotency_key: Option<String>,
    },
    /// Print events as JSON lines until the core goes away.
    Events {
        /// Keep printing events as they come (required).
        #[arg(long, required = true)]
        follow: bool,
        /// A topic to follow; repeat for more.
        #[arg(long = "topic", required = true)]
        topics: Vec<String>,
        /// Replay a topic's recent events after this sequence number; repeat per topic.
        #[arg(long = "since", value_name = "TOPIC=SEQ")]
        since: Vec<String>,
        /// The core instance the --since cursors came from (printed on stderr as
        /// `instance: <id>`); a core with another instance replays every topic from 0.
        #[arg(long, value_name = "ID")]
        instance: Option<String>,
    },
    /// Manage the core process.
    #[command(subcommand)]
    Core(CoreCommand),
    /// Create workspaces and choose the default one.
    #[command(subcommand)]
    Workspace(WorkspaceCommand),
    /// Tell the core's watcher that files changed (for folders it can't watch). Prints nothing
    /// on success.
    Notify {
        /// Who made the changes to the files named, when not you: an agent's kind
        /// (claude_code, tether, director). Without it the change is recorded as made by this
        /// caller. A folder named is reconciled, but its changes stay yours.
        #[arg(long, value_name = "KIND")]
        by: Option<String>,
        /// The session id of the agent that made the changes (with --by).
        #[arg(long, value_name = "ID", requires = "by")]
        session: Option<String>,
        /// The changed files or folders, inside the workspace.
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
    /// Make a big note for the orchestrator's queue, with no picture, and send it: the core's
    /// last events go with it (none when no core runs), and any attached files are copied in.
    /// Prints the note's id.
    Note {
        /// What the note says.
        text: String,
        /// The kind of note: change, broken or idea.
        #[arg(long, default_value = "change", value_parser = note::parse_kind)]
        kind: lil_notes::Kind,
        /// A file to copy into the note (at most 50 MB, not a folder or a link); repeat for
        /// more.
        #[arg(long = "attach", value_name = "FILE")]
        attach: Vec<PathBuf>,
    },
    /// Check the suite's state database, the workspace registry and the default workspace, and
    /// repair what is safe to repair. Anything persistent beyond that is done only after you
    /// type y.
    Doctor {
        /// List the diagnostics checks instead, one line each: its id, its error code, when it
        /// runs by itself (start, idle or doctor_only), its severity (problem or info) and its
        /// fixes.
        #[arg(long, conflicts_with = "check")]
        list: bool,
        /// Run only the diagnostics check <ID> and print its result. It changes nothing.
        #[arg(long, value_name = "ID")]
        check: Option<String>,
    },
    /// Open the confirmation window: starts lil-image.exe beside lil.exe on the confirmation
    /// <ID>, or on every pending one. It opens without taking the focus (its taskbar button
    /// flashes). For use at a terminal, not in scripts.
    ConfirmWindow {
        /// The confirmation to show (cf_ and 16 hex digits); without it, every pending one.
        id: Option<String>,
    },
    /// Run a Claude Code plugin hook: reads the hook JSON on stdin, prints the hook's answer
    /// (or nothing) and exits 0. Never starts the core.
    Hook {
        /// The hook event.
        #[arg(value_enum)]
        event: hook::HookEvent,
    },
    /// Backups to a drive: their status, a backup now, a drive's list of backups, a restore
    /// from one, reconnecting a drive that already holds backups, and restic's password
    /// command.
    #[command(subcommand)]
    Backup(BackupCommand),
    /// Run the tests that need real engines and hardware, from the source checkout: the
    /// `real_*` tests, attached to the ComfyUI on the configured port. Exits 2 outside the
    /// checkout.
    Test {
        /// Run the real-engine tests (required: the only kind this command runs).
        #[arg(long, required = true)]
        real: bool,
        /// Also record the ComfyUI shape fixtures into this folder (one subfolder per
        /// ComfyUI version).
        #[arg(long, value_name = "DIR")]
        record: Option<PathBuf>,
    },
}

#[derive(Debug, clap::Subcommand)]
pub enum WorkspaceCommand {
    /// Create a workspace (or register an existing one) and make it the default when none is set.
    Init {
        /// The workspace folder; it is created when it doesn't exist.
        path: PathBuf,
        /// The workspace's name (default: the folder's name).
        #[arg(long)]
        name: Option<String>,
        /// Make it the default workspace even when one is set.
        #[arg(long)]
        default: bool,
    },
    /// Make a workspace the default one the core serves.
    Use {
        /// A workspace folder (it holds lilith.yaml).
        path: PathBuf,
    },
}

#[derive(Debug, clap::Subcommand)]
pub enum BackupCommand {
    /// Show the backup status line, then each backup drive: its last backup and whether it is
    /// connected.
    Status {
        /// Print the whole backup state as JSON, each backup drive's id included.
        #[arg(long)]
        json: bool,
    },
    /// Back up now, to every connected backup drive in turn or to the one named. Needs LILITH
    /// running: it starts no core. Exits 0 when every backup is whole, 3 when one is partial and none
    /// failed, else 1.
    Run {
        /// Back up to this backup drive only: its id, as lil backup status --json shows it.
        #[arg(long, value_name = "ID")]
        destination: Option<String>,
    },
    /// List the backups on a backup drive, newest first.
    List {
        /// The backup drive's id, as lil backup status --json shows it.
        destination: String,
    },
    /// Restore the whole workspace, or the one file --path names, from a backup into an empty
    /// or new folder outside the workspace; nothing in the workspace changes. Exits 0, 3 when a
    /// restored file doesn't match its record, else 1.
    Restore {
        /// The backup drive's id, as lil backup status --json shows it.
        destination: String,
        /// The backup's id, short or full, as lil backup list shows it.
        backup_id: String,
        /// One file to restore, by its path relative to the workspace.
        #[arg(long, value_name = "WORKSPACE-RELATIVE PATH")]
        path: Option<String>,
        /// The folder to restore into: empty or new, outside the workspace and LILITH's own
        /// folders.
        #[arg(long, value_name = "FOLDER")]
        to: PathBuf,
    },
    /// Take back a drive that already holds LILITH backups, from your recovery sheet: pick the
    /// drive, then type the sheet's password (it isn't shown). Needs a terminal.
    Reconnect,
    /// restic's password command, not for people: prints the backup password for a restic
    /// LILITH started, and nothing for anyone else.
    PasswordCommand {
        /// The backup drive's id, as lil backup status --json shows it.
        destination: String,
    },
}

#[derive(Debug, clap::Subcommand)]
pub enum CoreCommand {
    /// Ask the core to finish its work and exit, then wait for it.
    Stop {
        /// How long to wait for the core to exit.
        #[arg(long, default_value_t = 60)]
        timeout_secs: u64,
    },
}

/// Runs a user command and returns `lil`'s exit code. The command logs to the channel's
/// `lil.<YYYY-MM-DD>.log` (ARCH-117, P4a-R20); a log that can't start stops no command.
pub fn run(cmd: UserCommand, global: &GlobalArgs) -> i32 {
    if let Ok(env) = Env::from_process() {
        let _ = lil_platform::logs::init(&env, "lil");
    }
    let result = match cmd {
        UserCommand::Status { json } => status::run(global, json),
        UserCommand::Call {
            tool,
            args,
            idempotency_key,
        } => call::run(global, &tool, args.as_deref(), idempotency_key),
        UserCommand::Events {
            follow: _,
            topics,
            since,
            instance,
        } => events::run(global, topics, &since, instance.as_deref()),
        UserCommand::Core(CoreCommand::Stop { timeout_secs }) => core::stop(global, timeout_secs),
        UserCommand::Workspace(WorkspaceCommand::Init {
            path,
            name,
            default,
        }) => workspace::init(global, &path, name.as_deref(), default),
        UserCommand::Workspace(WorkspaceCommand::Use { path }) => {
            workspace::use_default(global, &path)
        }
        UserCommand::Notify { by, session, paths } => {
            notify::run(global, &paths, by.as_deref(), session.as_deref())
        }
        UserCommand::Note { text, kind, attach } => note::run(global, &text, kind, &attach),
        UserCommand::Doctor { list: true, .. } => doctor::list(global),
        UserCommand::Doctor {
            check: Some(id), ..
        } => doctor::check(global, &id),
        UserCommand::Doctor { .. } => doctor::run(global),
        UserCommand::ConfirmWindow { id } => confirm_window::run(global, id.as_deref()),
        UserCommand::Hook { event } => Ok(hook::run(event, global)),
        UserCommand::Test { real: _, record } => test_real::run(record.as_deref()),
        UserCommand::Backup(BackupCommand::Status { json }) => backup::status(global, json),
        UserCommand::Backup(BackupCommand::Run { destination }) => {
            backup::run(global, destination.as_deref())
        }
        UserCommand::Backup(BackupCommand::List { destination }) => {
            backup::list(global, &destination)
        }
        UserCommand::Backup(BackupCommand::Restore {
            destination,
            backup_id,
            path,
            to,
        }) => backup::restore(global, &destination, &backup_id, path.as_deref(), &to),
        UserCommand::Backup(BackupCommand::Reconnect) => backup::reconnect(global),
        UserCommand::Backup(BackupCommand::PasswordCommand { destination }) => {
            Ok(backup::password_command(global, &destination))
        }
    };
    match result {
        Ok(code) | Err(Exit(code)) => code,
    }
}

/// A command that ended early with this exit code; its message is already on stderr.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Exit(pub(crate) i32);

/// Prints `message` on stderr: exit code 2.
pub(crate) fn cannot_run(message: impl Display) -> Exit {
    eprintln!("{message}");
    Exit(EXIT_CANNOT_RUN)
}

/// Writes `text` and a line end to stdout and flushes it.
pub(crate) fn print_line(text: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{text}")?;
    out.flush()
}

/// The configuration for this process's channel (`Env::from_process`) as a `cli` caller:
/// non-interactive with `--non-interactive`, never starting a core with `--no-start` or when
/// `start` says so, and no workspace (`"none"`).
pub(crate) fn config(global: &GlobalArgs, start: StartPolicy) -> Result<ClientConfig, Exit> {
    let env = Env::from_process()
        .map_err(|e| cannot_run(format!("Cannot tell which LILITH folders to use: {e}")))?;
    let mut cfg = ClientConfig::for_env(env, CallerKind::Cli)
        .map_err(|e| cannot_run(format!("Cannot find the folder lil runs from: {e}")))?;
    cfg.non_interactive = global.non_interactive;
    cfg.start = if global.no_start {
        StartPolicy::NoStart
    } else {
        start
    };
    Ok(cfg)
}

/// What [`connect`] does when the core can't use a workspace found from the current folder
/// (one not registered in `suite.toml`, or registered but not the default).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnknownCwdWorkspace {
    /// The command cannot run (exit 2) and says why: `call`, `events`.
    Fail,
    /// One warning line on stderr naming the folder, then no workspace: `status`.
    WarnAndUseNone,
}

/// Connects for `status`, `call` and `events`: the [`config`] with the workspace the `cli`
/// chain resolves (ARCH-030). `None` when no core runs and `--no-start` forbids starting one.
///
/// With `--no-start`, a workspace that cannot be resolved (a stale `default_workspace` in
/// `suite.toml`, say) is reported only when a core runs: with none, the command stays a silent
/// no-op (ARCH-018). The probe for a running core reports its own failures (an untrusted
/// core, say) rather than hiding them behind the workspace message.
///
/// A workspace the core does not know is named by its folder and where it came from
/// ([`ClientError::UnknownWorkspace`]); a registered one it doesn't serve
/// (`workspace.unsupported`) the same way. One found from the current folder is handled as
/// `unknown_cwd` says.
///
/// Under [`UnknownCwdWorkspace::WarnAndUseNone`] (`status`), a workspace failure while a core
/// runs (the chain can't name one, or the core refuses the one it names with `workspace.unknown`
/// or `workspace.unsupported`), except for a folder named by `--workspace`, is one warning line
/// and the status without a workspace, exit 0. So a workspace never makes `lil status
/// --no-start` exit 2 while a core runs, and the skill's 0/3 rule holds for it (ARCH-102). Other
/// failures still exit 2: an untrusted or incompatible core, one that is draining or doesn't
/// answer in time, and any `--workspace` error.
pub(crate) fn connect(
    global: &GlobalArgs,
    unknown_cwd: UnknownCwdWorkspace,
) -> Result<Option<BlockingClient>, Exit> {
    let mut cfg = config(global, StartPolicy::StartIfNeeded)?;
    let cwd = std::env::current_dir()
        .map_err(|e| cannot_run(format!("Cannot read the current folder: {e}")))?;
    let warn = unknown_cwd == UnknownCwdWorkspace::WarnAndUseNone;
    match resolve_workspace(&cfg.env, global.workspace.as_deref(), &cwd) {
        Ok(ws) => cfg.set_workspace(ws),
        Err(e) => {
            // A folder named by --workspace that isn't a workspace is the person's own mistake.
            let warn = warn && global.workspace.is_none();
            if cfg.start == StartPolicy::NoStart || warn {
                // Is a core running? Asked without a workspace, and never starting one.
                let mut probe = cfg.clone();
                probe.set_workspace(no_workspace());
                probe.start = StartPolicy::NoStart;
                match BlockingClient::connect(&probe) {
                    Err(ClientError::NotRunning) if cfg.start == StartPolicy::NoStart => {
                        return Ok(None);
                    }
                    // No core, and one may be started: the workspace message stands.
                    Err(ClientError::NotRunning) => {}
                    Ok(client) if warn => {
                        warn_without_workspace(&e.to_string());
                        return Ok(Some(client));
                    }
                    // A core runs: the workspace message stands.
                    Ok(_) => {}
                    Err(probe) => return Err(cannot_run(probe)),
                }
            }
            return Err(cannot_run(e));
        }
    }
    let warn_and_use_none = |cfg: &mut ClientConfig, why: &str| {
        warn_without_workspace(why);
        cfg.set_workspace(no_workspace());
        match BlockingClient::connect(cfg) {
            Ok(client) => Ok(Some(client)),
            Err(ClientError::NotRunning) => Ok(None),
            Err(e) => Err(cannot_run(e)),
        }
    };
    match BlockingClient::connect(&cfg) {
        Ok(client) => Ok(Some(client)),
        Err(ClientError::NotRunning) => Ok(None),
        Err(ClientError::UnknownWorkspace {
            origin:
                WorkspaceOrigin {
                    path,
                    source: WorkspaceSource::CurrentFolder,
                },
            ..
        }) if warn => warn_and_use_none(
            &mut cfg,
            &format!(
                "The workspace {} (found from the current folder) is not registered in suite.toml.",
                path.display()
            ),
        ),
        Err(
            e @ ClientError::UnknownWorkspace {
                origin:
                    WorkspaceOrigin {
                        source: WorkspaceSource::Default,
                        ..
                    },
                ..
            },
        ) if warn => warn_and_use_none(&mut cfg, &e.to_string()),
        // Registered, but not the workspace the core serves.
        Err(ClientError::Refused(error)) if error.code == WORKSPACE_UNSUPPORTED.code => {
            match cfg.workspace_origin.clone() {
                Some(WorkspaceOrigin {
                    path,
                    source: WorkspaceSource::CurrentFolder,
                }) if warn => warn_and_use_none(
                    &mut cfg,
                    &format!(
                        "The workspace {} (found from the current folder) is not the one the core serves.",
                        path.display()
                    ),
                ),
                Some(WorkspaceOrigin {
                    path,
                    source: WorkspaceSource::Flag,
                }) => Err(cannot_run(format!(
                    "The workspace \"{}\" ({}) is not the one the core serves. {}",
                    path.display(),
                    WorkspaceSource::Flag,
                    serves_only_default(registered_default(&cfg.env).as_deref())
                ))),
                _ if warn => warn_and_use_none(&mut cfg, &error.message),
                _ => Err(cannot_run(ClientError::Refused(error))),
            }
        }
        Err(e) => Err(cannot_run(e)),
    }
}

/// `status`'s one warning line when it shows the status without a workspace: `why`, a sentence.
fn warn_without_workspace(why: &str) {
    let why = why.trim_end();
    let stop = if why.ends_with(['.', '!', '?']) {
        ""
    } else {
        "."
    };
    eprintln!("warning: {why}{stop} Showing the status without a workspace.");
}

/// `"none"`: no workspace.
fn no_workspace() -> ResolvedWorkspace {
    ResolvedWorkspace {
        id: NO_WORKSPACE.to_string(),
        origin: None,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use clap::Parser as _;

    use super::*;
    use crate::{Cli, Command};

    fn parse(args: &[&str]) -> Cli {
        Cli::try_parse_from(args).unwrap_or_else(|e| panic!("{args:?}: {e}"))
    }

    fn user(cli: Cli) -> UserCommand {
        match cli.command {
            Command::User(cmd) => cmd,
            Command::Dev(_) => panic!("parsed as a dev command"),
        }
    }

    #[test] // spec: ARCH-016
    fn user_commands_parse() {
        assert!(matches!(
            user(parse(&["lil", "status"])),
            UserCommand::Status { json: false }
        ));
        assert!(matches!(
            user(parse(&["lil", "status", "--json"])),
            UserCommand::Status { json: true }
        ));

        match user(parse(&["lil", "call", "test.echo"])) {
            UserCommand::Call {
                tool,
                args,
                idempotency_key,
            } => {
                assert_eq!(tool, "test.echo");
                assert_eq!(args, None);
                assert_eq!(idempotency_key, None);
            }
            _ => panic!("not a call"),
        }
        match user(parse(&[
            "lil",
            "call",
            "test.write",
            "{\"label\":\"Ünïcödé space\"}",
            "--idempotency-key",
            "k1",
        ])) {
            UserCommand::Call {
                tool,
                args,
                idempotency_key,
            } => {
                assert_eq!(tool, "test.write");
                assert_eq!(args.as_deref(), Some("{\"label\":\"Ünïcödé space\"}"));
                assert_eq!(idempotency_key.as_deref(), Some("k1"));
            }
            _ => panic!("not a call"),
        }
        assert!(matches!(
            user(parse(&["lil", "call", "test.echo", "-"])),
            UserCommand::Call { args: Some(a), .. } if a == "-"
        ));

        match user(parse(&[
            "lil", "events", "--follow", "--topic", "test:a", "--topic", "test:b", "--since",
            "test:a=0",
        ])) {
            UserCommand::Events {
                follow,
                topics,
                since,
                instance,
            } => {
                assert!(follow);
                assert_eq!(topics, ["test:a", "test:b"]);
                assert_eq!(since, ["test:a=0"]);
                assert_eq!(instance, None);
            }
            _ => panic!("not events"),
        }

        assert!(matches!(
            user(parse(&["lil", "core", "stop"])),
            UserCommand::Core(CoreCommand::Stop { timeout_secs: 60 })
        ));
        assert!(matches!(
            user(parse(&["lil", "core", "stop", "--timeout-secs", "5"])),
            UserCommand::Core(CoreCommand::Stop { timeout_secs: 5 })
        ));

        // No subcommand, an unknown one, or `core` alone is a usage error.
        for bad in [
            &["lil"][..],
            &["lil", "nonsense"],
            &["lil", "core"],
            &["lil", "call"],
        ] {
            assert!(Cli::try_parse_from(bad).is_err(), "{bad:?} parsed");
        }
    }

    #[test] // spec: ARCH-003, ARCH-090
    fn workspace_init_and_use_parse() {
        match user(parse(&["lil", "workspace", "init", r"C:\ws\Ünïcödé space"])) {
            UserCommand::Workspace(WorkspaceCommand::Init {
                path,
                name,
                default,
            }) => {
                assert_eq!(path, PathBuf::from(r"C:\ws\Ünïcödé space"));
                assert_eq!(name, None);
                assert!(!default);
            }
            other => panic!("not workspace init: {other:?}"),
        }
        match user(parse(&[
            "lil",
            "workspace",
            "init",
            "rel ws",
            "--name",
            "Ünïcödé space",
            "--default",
        ])) {
            UserCommand::Workspace(WorkspaceCommand::Init {
                path,
                name,
                default,
            }) => {
                assert_eq!(path, PathBuf::from("rel ws"));
                assert_eq!(name.as_deref(), Some("Ünïcödé space"));
                assert!(default);
            }
            other => panic!("not workspace init: {other:?}"),
        }
        match user(parse(&[
            "lil",
            "--no-start",
            "workspace",
            "use",
            r"D:\other",
        ])) {
            UserCommand::Workspace(WorkspaceCommand::Use { path }) => {
                assert_eq!(path, PathBuf::from(r"D:\other"));
            }
            other => panic!("not workspace use: {other:?}"),
        }
        for bad in [
            &["lil", "workspace"][..],
            &["lil", "workspace", "init"],
            &["lil", "workspace", "use"],
            &["lil", "workspace", "use", "a", "b"],
            &["lil", "workspace", "drop", "a"],
        ] {
            assert!(Cli::try_parse_from(bad).is_err(), "{bad:?} parsed");
        }
    }

    #[test] // spec: ARCH-016, ARCH-073
    fn notify_parses() {
        match user(parse(&[
            "lil",
            "notify",
            r"C:\ws\Ünïcödé space\a.png",
            "rel/b.png",
        ])) {
            UserCommand::Notify { paths, by, session } => {
                assert_eq!(
                    paths,
                    [
                        PathBuf::from(r"C:\ws\Ünïcödé space\a.png"),
                        PathBuf::from("rel/b.png")
                    ]
                );
                assert_eq!((by, session), (None, None));
            }
            other => panic!("not notify: {other:?}"),
        }
        assert!(matches!(
            user(parse(&["lil", "--no-start", "notify", "a.png"])),
            UserCommand::Notify { .. }
        ));
        assert!(
            Cli::try_parse_from(["lil", "notify"]).is_err(),
            "notify needs a path"
        );
    }

    #[test] // spec: CORE-034, ARCH-103
    fn notify_cli_parses_by_and_session() {
        match user(parse(&[
            "lil",
            "--no-start",
            "notify",
            "--by",
            "claude_code",
            "--session",
            "s1",
            "a.png",
        ])) {
            UserCommand::Notify { paths, by, session } => {
                assert_eq!(paths, [PathBuf::from("a.png")]);
                assert_eq!(by.as_deref(), Some("claude_code"));
                assert_eq!(session.as_deref(), Some("s1"));
            }
            other => panic!("not notify: {other:?}"),
        }
        match user(parse(&["lil", "notify", "a.png", "--by", "tether"])) {
            UserCommand::Notify { by, session, .. } => {
                assert_eq!(by.as_deref(), Some("tether"));
                assert_eq!(session, None);
            }
            other => panic!("not notify: {other:?}"),
        }
        for bad in [
            &["lil", "notify", "--session", "s1", "a.png"][..],
            &["lil", "notify", "--by", "claude_code"],
            &["lil", "notify", "a.png", "--by"],
        ] {
            assert!(Cli::try_parse_from(bad).is_err(), "{bad:?} parsed");
        }
    }

    #[test] // spec: CORE-004, CORE-040
    fn doctor_parses() {
        assert!(matches!(
            user(parse(&["lil", "doctor"])),
            UserCommand::Doctor {
                list: false,
                check: None
            }
        ));
        let cli = parse(&["lil", "--non-interactive", "doctor"]);
        assert!(cli.global.non_interactive);
        assert!(matches!(
            user(cli),
            UserCommand::Doctor {
                list: false,
                check: None
            }
        ));
        assert!(
            Cli::try_parse_from(["lil", "doctor", "extra"]).is_err(),
            "doctor takes no positional argument"
        );
        // QA-108: `--list` and `--check <id>`, not both.
        assert!(matches!(
            user(parse(&["lil", "doctor", "--list"])),
            UserCommand::Doctor {
                list: true,
                check: None
            }
        ));
        match user(parse(&["lil", "doctor", "--check", "git.core_longpaths"])) {
            UserCommand::Doctor { list: false, check } => {
                assert_eq!(check.as_deref(), Some("git.core_longpaths"));
            }
            other => panic!("not doctor --check: {other:?}"),
        }
        assert!(Cli::try_parse_from(["lil", "doctor", "--check"]).is_err());
        assert!(Cli::try_parse_from(["lil", "doctor", "--list", "--check", "x"]).is_err());
    }

    #[test] // spec: OPS-078
    fn backup_commands_parse() {
        assert!(matches!(
            user(parse(&["lil", "backup", "status", "--json"])),
            UserCommand::Backup(BackupCommand::Status { json: true })
        ));
        assert!(matches!(
            user(parse(&["lil", "backup", "run"])),
            UserCommand::Backup(BackupCommand::Run { destination: None })
        ));
        assert!(matches!(
            user(parse(&["lil", "backup", "run", "--destination", "dst_0123abcd"])),
            UserCommand::Backup(BackupCommand::Run { destination: Some(d) }) if d == "dst_0123abcd"
        ));
        assert!(matches!(
            user(parse(&["lil", "backup", "list", "dst_0123abcd"])),
            UserCommand::Backup(BackupCommand::List { destination }) if destination == "dst_0123abcd"
        ));
        assert!(matches!(
            user(parse(&["lil", "backup", "reconnect"])),
            UserCommand::Backup(BackupCommand::Reconnect)
        ));
        for bad in [
            &["lil", "backup"][..],
            &["lil", "backup", "list"],
            &["lil", "backup", "run", "dst_0123abcd"],
            // The password is never an argument.
            &["lil", "backup", "reconnect", "ABCD EFGH"],
        ] {
            assert!(Cli::try_parse_from(bad).is_err(), "{bad:?} parsed");
        }
    }

    #[test] // spec: ARCH-016
    fn events_needs_follow_and_a_topic() {
        assert!(Cli::try_parse_from(["lil", "events", "--topic", "test:a"]).is_err());
        assert!(Cli::try_parse_from(["lil", "events", "--follow"]).is_err());
        assert!(Cli::try_parse_from(["lil", "events"]).is_err());
        assert!(matches!(
            user(parse(&["lil", "events", "--follow", "--topic", "test:a"])),
            UserCommand::Events { follow: true, .. }
        ));
    }

    #[test] // spec: ARCH-016, ARCH-018, ARCH-030
    fn global_flags_work_before_and_after_the_subcommand() {
        let ws = Path::new(r"C:\ws\Ünïcödé space");
        for args in [
            &[
                "lil",
                "--workspace",
                r"C:\ws\Ünïcödé space",
                "--non-interactive",
                "--no-start",
                "status",
            ][..],
            &[
                "lil",
                "status",
                "--workspace",
                r"C:\ws\Ünïcödé space",
                "--non-interactive",
                "--no-start",
            ],
            &[
                "lil",
                "--no-start",
                "call",
                "test.echo",
                "--non-interactive",
                "--workspace",
                r"C:\ws\Ünïcödé space",
            ],
            &[
                "lil",
                "core",
                "stop",
                "--no-start",
                "--non-interactive",
                "--workspace",
                r"C:\ws\Ünïcödé space",
            ],
            &[
                "lil",
                "--non-interactive",
                "events",
                "--follow",
                "--topic",
                "test:a",
                "--no-start",
                "--workspace",
                r"C:\ws\Ünïcödé space",
            ],
        ] {
            let cli = parse(args);
            assert_eq!(cli.global.workspace.as_deref(), Some(ws), "{args:?}");
            assert!(cli.global.non_interactive, "{args:?}");
            assert!(cli.global.no_start, "{args:?}");
            assert!(matches!(cli.command, Command::User(_)), "{args:?}");
        }

        let plain = parse(&["lil", "status"]);
        assert_eq!(plain.global.workspace, None);
        assert!(!plain.global.non_interactive);
        assert!(!plain.global.no_start);
    }

    #[test] // spec: ARCH-016
    fn dev_commands_still_parse() {
        let cli = parse(&["lil", "dev", "merge", "3"]);
        assert!(matches!(
            cli.command,
            Command::Dev(crate::dev::DevCommand::Merge {
                pr: 3,
                passphrase: false
            })
        ));
        assert!(matches!(
            parse(&["lil", "dev", "merge", "3", "--passphrase"]).command,
            Command::Dev(crate::dev::DevCommand::Merge {
                pr: 3,
                passphrase: true
            })
        ));
        assert!(matches!(
            parse(&["lil", "dev", "spec-tests"]).command,
            Command::Dev(crate::dev::DevCommand::SpecTests)
        ));
    }

    #[test] // spec: ARCH-016
    fn dev_commands_reject_user_global_flags() {
        // The user flags are clap `global = true`, so they parse after a dev command too;
        // `any_set` sees each of them, and none on a plain command.
        for (args, set) in [
            (&["lil", "dev", "spec-report"][..], false),
            (&["lil", "dev", "spec-report", "--no-start"], true),
            (&["lil", "--non-interactive", "dev", "spec-report"], true),
            (
                &[
                    "lil",
                    "dev",
                    "spec-report",
                    "--workspace",
                    r"C:\ws\Ünïcödé space",
                ],
                true,
            ),
            (&["lil", "status"], false),
            (&["lil", "--no-start", "status"], true),
        ] {
            let cli = parse(args);
            assert_eq!(cli.global.any_set(), set, "{args:?}");
        }

        // The real `lil` refuses them on `lil dev`: exit 2 and the message, and the dev command
        // never runs (`spec-report` would print its report on stdout).
        let env = lil_testkit::TestEnv::new();
        for flags in [
            &["--no-start"][..],
            &["--non-interactive"],
            &["--workspace", "Ünïcödé space"],
        ] {
            let mut args = vec!["dev", "spec-report"];
            args.extend_from_slice(flags);
            let out = env.lil(&args);
            assert_eq!(out.code, 2, "{args:?}: {out:?}");
            assert!(
                out.stderr.contains(
                    "`lil dev` doesn't take --workspace, --non-interactive or --no-start."
                ),
                "{args:?}: {out:?}"
            );
            assert!(out.stdout.is_empty(), "{args:?}: {out:?}");
        }
    }
}
