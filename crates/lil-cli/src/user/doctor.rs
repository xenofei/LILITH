//! `lil doctor` (CORE-004, CORE-040, ARCH-085, QA-060; owner decision 5): one line per check on
//! stdout, `ok: …`, `fixed: …` or `problem: … — <what to do>`; questions and explanations go to
//! stderr. Exit code 0 when no problem remains, 1 when one does, 2 when it couldn't run. A check
//! may take minutes on a slow PC: the doctor says that it checks, again every 15 s, and waits as
//! long as the core answers `core/ping` ([`STILL_CHECKING`]).
//!
//! In order:
//! 1. The suite `state.db` ([`inspect_suite_state`]). A damaged or newer one is explained and
//!    set aside as `state.db.damaged-<utc>` (with its `-wal`, `-shm` and `-journal`) only after
//!    the person types `y`; a hot rollback journal is offered to SQLite's own recovery first.
//!    `-wal`, `-shm` or `-journal` files left without their database are set aside the same way.
//!    Nothing is offered while a core runs on the channel (it holds the files open).
//!    With `--non-interactive` nothing is asked and nothing is moved. If a problem remains, the
//!    core can't start, so step 3 is skipped (`problem: workspace checks skipped — the core
//!    can't start`).
//! 2. `suite.toml` ([`inspect_suite_toml`]), never through the `cli` workspace chain, so a stale
//!    default is reported, not refused. Without a default workspace step 3 is skipped, and so
//!    it is when its folder can't be found or can't be listed, which is a `problem:`.
//!
//!    Step 2b: the default workspace's `state.db` in its local folder ([`workspace_state_db`];
//!    plan-2b Minor 7), checked and set aside exactly as in step 1. While a problem remains the
//!    core can't open the workspace, so step 3 is skipped.
//! 3. `workspace.doctor {fix: true}` over a connection whose hello names the default workspace.
//!    When `git.core_autocrlf` is a problem, `lil` asks, and only a `y` sets it to `false` in the
//!    repository's own config ([`set_repo_autocrlf_false`]); never with `--non-interactive`.
//!    When `legacy.names` is a problem (a workspace from before the rename), `lil` explains and
//!    asks, and only a `y` calls `workspace.doctor {fix: true, offers: ["legacy_names"]}`, so the
//!    core renames them through its store; never with `--non-interactive`. Lines may also be
//!    `info: …` and `skipped: …`. The `claude.*` checks are shown only when Claude Code is
//!    here (step 4); when `claude.rules` reports missing rules, `lil` asks, and only a `y` calls
//!    `workspace.doctor {fix: true, offers: ["claude_rules"]}`, so the core adds them to the
//!    workspace's `.claude/settings.json` through its store; never with `--non-interactive`.
//!    A check that names an `offer` (`lfs.baseline`'s `lfs_baseline`, `git.pre_commit`'s
//!    `pre_commit`; ARCH-086) is asked about the same way, and only a `y` calls
//!    `workspace.doctor {fix: true, offers: [<offer>]}`, so the core appends the LFS baseline
//!    block to `.gitattributes` or installs the pre-commit size guard; never with
//!    `--non-interactive`. Its last checks open each backup drive's backups, one drive after
//!    another, each in at most [`PROBE_CALLS`] restic calls of [`PROBE_SECS`] (`snapshots`, and
//!    on a stale lock `unlock` and `snapshots` once more): when `suite.toml` lists a backup drive
//!    ([`lists_backup_drives`], which touches no drive), [`backup_checks_line`] goes to stderr
//!    before every call, an offer's included, so a wait there is explained.
//!    Beside `workspace.doctor`'s checks, the diagnostics check `git_floor` (OPS-006: Git 2.38
//!    and Git LFS 3.8 or later) runs over the same connection as `--check git_floor` runs it,
//!    printing `<state>: <detail>`; it only reports.
//! 4. Claude Code (AI-114, AI-117, ARCH-104, ARCH-108): `claude.exe` on `PATH` (on a test channel
//!    only the test kit's, in this executable's folder); the plugin `worldwright@lilith` at
//!    1.3.1 in the default profile (the folder `CLAUDE_CONFIG_DIR` names, else Claude Code's
//!    own; the doctor never sets it), installed or updated in place with Claude Code's own
//!    commands only after the person types `y`, never removed; the plugin's options
//!    `lil_mcp_path` and `lil_path` (read from the profile's `settings.json`, never written)
//!    set to `lil-mcp.exe` and `lil.exe` in a folder the running channel trusts, else a
//!    `problem:` naming the path to enter; and the plugin's skills that still write workspace
//!    files directly, from its `skills-inventory.toml`.
//! 5. ComfyUI's `pass_env` (ruling P3-R31): a `[engines.comfyui] pass_env` name the engine
//!    environment scrub still refuses (the suite's own or a paid-provider prefix), or one that
//!    can never name a variable, is a `problem:` naming the entry; nothing is written. Healthy
//!    or empty `pass_env` prints nothing.
//! 6. The notification setup (APP-020–022; P4a-R26; Appendix G "Activation and
//!    registration"): the AUMID shortcut, and the channel's `lil:` scheme and `.lilref`
//!    handlers each on its own, checked against the channel's `lil-image.exe` and written
//!    through `lil_platform` only after the person types `y` at a terminal; never with
//!    `--non-interactive`. A handler another channel, build or program holds is a `warning:`
//!    and kept; only the missing ones are written. Outside a test channel nothing is offered
//!    while that `lil-image.exe` isn't there. After a write, a running core re-reads its
//!    notification path (`desktop.get {fresh}`).
//! 7. ComfyUI (ARCH-065, CORE-130, CORE-164), from a core that ran before step 3 (none is
//!    started for it, and one step 3 started isn't read yet): a `warning:` for each
//!    `engines.environment` change, dated and with the rollback hint; the asset catalogue
//!    line; and the `models.report` counts as `info:`.
//!
//! The diagnostics checks (QA-108; Appendix M "Diagnostics checks"): `lil doctor --list` prints
//! each check's id, code, when it runs by itself, severity and fixes (`diagnostics.checks`), and
//! `lil doctor --check <id>` runs that one alone (`diagnostics.check_run`), which changes nothing, printing
//! `<state>: <detail>`; an unknown id can't run (exit 2).

use std::ffi::OsStr;
use std::fmt::Write as _;
use std::io::{self, BufRead as _, IsTerminal as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lil_client::blocking::BlockingClient;
use lil_client::doctor::{
    SUITE_STATE_SCHEMA, StateFileState, SuiteTomlState, WORKSPACE_STATE_SCHEMA,
    comfy_pass_env_problems, comfy_pass_env_warnings, core_running, finish_recovery_at,
    inspect_state_db, inspect_suite_toml, lists_backup_drives, set_aside_db, set_aside_suffix,
    set_repo_autocrlf_false, workspace_state_db,
};
use lil_client::{ClientError, StartPolicy, WorkspaceOrigin, WorkspaceSource};
use lil_platform::desktop::{
    HandlerPart, HandlerParts, ShortcutState, handler_parts, register_handlers, register_lilref,
    register_scheme, shortcut_state, write_shortcut,
};
use lil_platform::names::{
    LEGACY_WORKSPACE_DIR, LEGACY_WORKSPACE_FILE, WORKSPACE_DIR, WORKSPACE_FILE,
};
use lil_platform::paths::folder_key;
use lil_platform::process::{current_exe_dir, find_on_path, run_hidden};
use lil_platform::{Channel, ENV_CHANNEL, ENV_TEST_DOCTOR_STDIN, Env};
use lil_protocol::backup::{PROBE_CALLS, PROBE_SECS};
use lil_protocol::{Outcome, ToolOutput};
use serde_json::{Map, Value};

use super::{EXIT_ERROR_RESULT, EXIT_OK, Exit, GlobalArgs, cannot_run, config, print_line};

/// The check whose fix only the person may confirm.
const AUTOCRLF_CHECK: &str = "git.core_autocrlf";
/// The diagnostics check of the Git and Git LFS versions (OPS-006), run beside
/// `workspace.doctor`'s checks.
const GIT_FLOOR_CHECK: &str = "git_floor";
/// The check whose rename runs only as an offer, after the person's `y` (owner question 1).
const LEGACY_CHECK: &str = "legacy.names";
/// The checks the legacy-name offer reports on.
const LEGACY_CHECKS: &str = "legacy.";

/// What has been printed so far.
#[derive(Debug, Default)]
struct Report {
    problems: usize,
}

impl Report {
    fn line(&mut self, state: &str, detail: &str) {
        if state == "problem" {
            self.problems += 1;
        }
        let _ = print_line(&format!("{state}: {}", one_line(detail)));
    }

    fn ok(&mut self, detail: &str) {
        self.line("ok", detail);
    }

    fn fixed(&mut self, detail: &str) {
        self.line("fixed", detail);
    }

    fn problem(&mut self, detail: &str) {
        self.line("problem", detail);
    }

    /// Worth knowing, but not a problem: the exit code is unchanged.
    fn warning(&mut self, detail: &str) {
        self.line("warning", detail);
    }
}

/// `detail` on one line: `lil doctor` prints one line per check (Appendix D), while a check's
/// detail puts each of its paths or reasons on its own line (Appendix M "App reports").
fn one_line(detail: &str) -> String {
    let mut out = String::new();
    for part in detail.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if !out.is_empty() {
            out.push_str(if out.ends_with([':', '.']) { " " } else { "; " });
        }
        out.push_str(part);
    }
    out
}

/// `lil doctor`.
pub(super) fn run(global: &GlobalArgs) -> Result<i32, Exit> {
    let env = Env::from_process()
        .map_err(|e| cannot_run(format!("Cannot tell which LILITH folders to use: {e}")))?;
    let interactive = !global.non_interactive;
    let mut report = Report::default();
    let claude = find_claude(&env);

    // 1.
    let blocked = state_db(
        global,
        &env,
        &Db::suite(&env),
        None,
        interactive,
        &mut report,
    )?;

    // 2.
    let workspace = match inspect_suite_toml(&env) {
        SuiteTomlState::Missing | SuiteTomlState::NoDefault => {
            report.ok("no default workspace; workspace checks skipped");
            None
        }
        SuiteTomlState::Unreadable(why) => {
            report.problem(&format!(
                "the workspace registry can't be used: {why} — fix the file, or make a \
                 workspace the default with lil workspace use \"<path>\""
            ));
            None
        }
        SuiteTomlState::DefaultMissing(path) => {
            report.problem(&format!(
                "the default workspace {} can't be found — if it is on a drive that isn't \
                 connected, connect the drive; else choose the workspace to use with lil \
                 workspace use \"<path>\"",
                path.display()
            ));
            None
        }
        // The workspace checks can look at nothing then, and each is `skipped`.
        SuiteTomlState::Ok { default, id } => match std::fs::read_dir(&default) {
            Ok(_) => {
                report.ok(&format!("default workspace: {}", default.display()));
                Some((default, id))
            }
            Err(e) => {
                report.problem(&format!(
                    "the default workspace {} can't be read: {e} — check that your Windows \
                     account may open the folder, then run lil doctor again",
                    default.display()
                ));
                None
            }
        },
    };
    if let Some(skipped) = blocked {
        report.problem(&skipped);
        return Ok(EXIT_ERROR_RESULT);
    }

    // 2b.
    if let Some((default, id)) = &workspace {
        let blocked = match workspace_state_db(&env, default) {
            Ok(path) => state_db(
                global,
                &env,
                &Db::workspace(path),
                Some((default, id)),
                interactive,
                &mut report,
            )?,
            Err(e) => {
                report.problem(&format!(
                    "the local folder of the workspace {} can't be found: {e} — check that \
                     the folder is there",
                    default.display()
                ));
                Some("workspace checks skipped — the core can't open the workspace".to_string())
            }
        };
        if let Some(skipped) = blocked {
            report.problem(&skipped);
            return Ok(EXIT_ERROR_RESULT);
        }
    }

    // 3. (Step 7 reads only a core that ran before this step could start one.)
    let core_was_running = core_running(&env);
    if let Some((default, id)) = workspace {
        let claude_here = claude.is_some();
        let backup_drives = lists_backup_drives(&env);
        workspace_checks(
            global,
            interactive,
            &default,
            id,
            claude_here,
            backup_drives,
            &mut report,
        )?;
    }

    // 4.
    claude_code(&env, claude.as_deref(), interactive, &mut report);

    // 5. ComfyUI's `pass_env` (ruling P3-R31): a listed name the scrub still refuses, or one
    // that can never match, is reported here, never let through silently.
    comfy_pass_env(&env, &mut report);

    // 6.
    notification_setup(global, &env, interactive, &mut report);

    // 7.
    comfyui_engine(global, &env, core_was_running, &mut report)?;

    Ok(if report.problems == 0 {
        EXIT_OK
    } else {
        EXIT_ERROR_RESULT
    })
}

/// A state database a step checks: the suite one (step 1) or the default workspace's (step 2b).
struct Db {
    /// "the suite state database" or "the workspace state database".
    label: &'static str,
    path: PathBuf,
    /// The schema this build knows for it.
    known: i64,
    /// Why step 3 is skipped while it can't be used.
    cant_use: &'static str,
    /// Why step 3 is skipped while side files are left without it.
    leftovers_skip: &'static str,
    /// What setting it aside means, in plain words.
    explained: &'static str,
    /// What happens after it was set aside.
    fresh: &'static str,
    /// The `ok` line when there is none yet.
    missing: &'static str,
    /// It holds the marks of the backup drives whose recovery sheet isn't known to have been
    /// seen (the suite one): setting it aside drops them ([`MARKS_SET_ASIDE`]).
    holds_marks: bool,
}

impl Db {
    /// The suite `state.db` (step 1).
    fn suite(env: &Env) -> Db {
        Db {
            label: "the suite state database",
            path: env.suite_state_db(),
            known: SUITE_STATE_SCHEMA,
            cant_use: "workspace checks skipped — the core can't start",
            leftovers_skip: "workspace checks skipped — the leftover files must be set aside \
                 before the core starts",
            explained: SET_ASIDE_EXPLAINED,
            fresh: "the core starts with a fresh database",
            missing: "no suite state database yet; the core creates one when it starts",
            holds_marks: true,
        }
    }

    /// The default workspace's `state.db`, in its local folder (step 2b).
    fn workspace(path: PathBuf) -> Db {
        Db {
            label: "the workspace state database",
            path,
            known: WORKSPACE_STATE_SCHEMA,
            cant_use: "workspace checks skipped — the core can't open the workspace",
            leftovers_skip: "workspace checks skipped — the leftover files must be set aside \
                 before the core opens the workspace",
            explained: WORKSPACE_SET_ASIDE_EXPLAINED,
            fresh: "the core makes a fresh one when it opens the workspace",
            missing: "no workspace state database yet; the core creates one when it opens the \
                 workspace",
            holds_marks: false,
        }
    }
}

/// Steps 1 and 2b: the database `db`. A damaged or newer one is explained and set aside as
/// `state.db.damaged-<utc>` (with its `-wal`, `-shm` and `-journal`) only after the person
/// types `y`; a hot rollback journal is offered to SQLite's own recovery first; side files left
/// without their database are set aside the same way. Nothing is offered while a core runs on
/// the channel, and nothing is asked or moved with `--non-interactive`. Returns why step 3 is
/// skipped when a problem remains.
///
/// A core that runs is first waited for until it has finished starting ([`core_started`]),
/// since a starting core may be creating the database; one that doesn't answer in time ends
/// the doctor with the client's words, and nothing is said about the database.
///
/// A database read as having a hot journal or as damaged may be one that is being made: it is
/// read again once that is over when a core has started since the first look (its handshake
/// comes once its suite `state.db` is open), and, for the default workspace's (`workspace`,
/// its folder and id), when a core runs at all, after that core's open of the workspace
/// ([`workspace_opened`]): a core that serves opens it in the background, and that open
/// creates the database. The other states need no second look, and leftover side files never
/// get one: an open would make a fresh database beside them.
fn state_db(
    global: &GlobalArgs,
    env: &Env,
    db: &Db,
    workspace: Option<(&Path, &str)>,
    interactive: bool,
    report: &mut Report,
) -> Result<Option<String>, Exit> {
    let mut running = core_started(global, env)?;
    let mut state = inspect_state_db(&db.path, !running, db.known);
    if matches!(
        state,
        StateFileState::HotJournal | StateFileState::Damaged(_)
    ) {
        let look_again = if running {
            workspace.is_some()
        } else {
            running = core_started(global, env)?;
            running
        };
        if look_again {
            if let Some((default, id)) = workspace {
                workspace_opened(global, default, id)?;
                running = core_started(global, env)?;
            }
            state = inspect_state_db(&db.path, !running, db.known);
        }
    }
    Ok(check_state_db(env, db, interactive, running, state, report))
}

/// Waits until the running core's open of the workspace `id` (at `default`) is over, or isn't
/// happening: one light read in it (`projects.list`), never starting a core. A call in the
/// workspace joins its open when one runs, and an open that fails answers an error; either
/// answer, or the core going away, ends the wait. A first open can take long, so the read is
/// waited for as [`STILL_CHECKING`] says, in words of its own.
///
/// # Errors
/// The client's words for a core that doesn't answer in time ([`ClientError::Timeout`]): not
/// its connect within the client's start limit, or not its pings while the read waits.
fn workspace_opened(global: &GlobalArgs, default: &Path, id: &str) -> Result<(), Exit> {
    let mut cfg = config(global, StartPolicy::NoStart)?;
    cfg.start = StartPolicy::NoStart;
    cfg.workspace = id.to_string();
    cfg.workspace_origin = Some(WorkspaceOrigin {
        path: default.to_path_buf(),
        source: WorkspaceSource::Default,
    });
    say("Waiting for LILITH to open the workspace\u{2026}");
    let still = &mut || say("Still waiting for LILITH to open the workspace\u{2026}");
    let answer = match BlockingClient::connect(&cfg) {
        Ok(client) => client.call_tool_while_answering("projects.list", Map::new(), still),
        Err(e) => Err(e),
    };
    match answer {
        Err(e @ ClientError::Timeout) => Err(cannot_run(e)),
        // Answered (an error answer included), or the core went away: the open is over.
        _ => Ok(()),
    }
}

/// Whether a core runs on the channel, once it has finished starting: while one is there,
/// the doctor connects to it, never starting one, and waits for its handshake, which a core
/// answers only once its suite `state.db` is open. A core that is gone meanwhile (it may have
/// stopped on its database), or that answered nothing, is looked for again: another may have
/// started. The looking has one client start limit (`start_timeout`); a core it has connected
/// to gets, for its handshake, what was left of the limit when that connect began, counted anew.
///
/// It ends in one of three ways, each looked at before a connect: no core on the pipe
/// (`false`); something there (`true`): a core that answered, or a pipe that is still held by a
/// program that is not a trusted core ([`ClientError::Untrusted`]) or that can't be opened
/// ([`ClientError::Io`], access denied, say; a core that is closing can look like either for a
/// moment), beside which the doctor goes on, reading the databases as beside a running core and
/// offering no repair (a later step's connect then says what is wrong); or the limit used up.
///
/// # Errors
/// [`ClientError::Timeout`]'s words when the limit is used up with no answer from a core and,
/// last, no such pipe; a connect that runs out of time after such a pipe was seen counts as
/// that pipe (the doctor's own look may have taken its one free pipe instance).
fn core_started(global: &GlobalArgs, env: &Env) -> Result<bool, Exit> {
    // A pause between two looks, and the least time left worth a connect.
    const PAUSE: Duration = Duration::from_millis(25);
    let mut cfg = config(global, StartPolicy::NoStart)?;
    cfg.start = StartPolicy::NoStart;
    let deadline = std::time::Instant::now() + cfg.start_timeout;
    // Whether the last answer, and any answer, of this wait was such a pipe's: an untrusted
    // program's, or one that can't be opened.
    let (mut last_held, mut seen_held) = (false, false);
    loop {
        if !core_running(env) {
            return Ok(false);
        }
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left <= PAUSE {
            return if last_held {
                Ok(true)
            } else {
                Err(cannot_run(ClientError::Timeout))
            };
        }
        cfg.start_timeout = left;
        match BlockingClient::connect(&cfg) {
            // A core answered: its handshake, or an answer refusing it.
            Ok(_)
            | Err(
                ClientError::Incompatible { .. }
                | ClientError::Refused(_)
                | ClientError::UnknownWorkspace { .. }
                | ClientError::Protocol(_),
            ) => return Ok(true),
            Err(ClientError::Timeout) if seen_held => return Ok(true),
            Err(e @ ClientError::Timeout) => return Err(cannot_run(e)),
            Err(e) => {
                last_held = matches!(e, ClientError::Untrusted { .. } | ClientError::Io(_));
                seen_held |= last_held;
                std::thread::sleep(PAUSE);
            }
        }
    }
}

/// [`state_db`] once whether a core runs (`running`) and what the database is (`state`, read
/// with `immutable=1` only while none runs) are known.
fn check_state_db(
    env: &Env,
    db: &Db,
    interactive: bool,
    running: bool,
    mut state: StateFileState,
    report: &mut Report,
) -> Option<String> {
    let path = &db.path;
    let label = db.label;
    if state == StateFileState::HotJournal {
        let what = format!(
            "{label} at {} was left mid-write by a crash",
            path.display()
        );
        if !interactive {
            report.problem(&format!(
                "{what} — run lil doctor interactively to let SQLite finish its recovery"
            ));
            return Some(db.cant_use.to_string());
        }
        if running {
            report.problem(&format!("{what} — {STOP_THE_CORE}"));
            return Some(db.cant_use.to_string());
        }
        say(&format!(
            "{} at {} was left mid-write by a crash. Nothing has been changed yet. SQLite can \
             finish its recovery: it undoes the write the crash cut short.",
            capitalised(label),
            path.display()
        ));
        if !ask("Let SQLite finish its recovery? [y/N] ") {
            report.problem(&format!(
                "{what} — run lil doctor again and answer y to let SQLite finish its recovery"
            ));
            return Some(db.cant_use.to_string());
        }
        // A core may have started while the question was on screen.
        if core_running(env) {
            report.problem(&format!("{what} — {STOP_THE_CORE}"));
            return Some(db.cant_use.to_string());
        }
        match finish_recovery_at(path, db.known) {
            Ok(StateFileState::Healthy) => {
                report.fixed(&format!("SQLite finished the recovery of {label}"));
                return None;
            }
            Ok(after) => {
                say("SQLite finished its recovery, but the database still can't be used.");
                state = after;
            }
            Err(e) => {
                report.problem(&format!(
                    "{what}, and the recovery couldn't run: {e} — close the LILITH apps, \
                     then run lil doctor again"
                ));
                return Some(db.cant_use.to_string());
            }
        }
    }
    let (what, skip, explain, question, them) = match &state {
        StateFileState::Missing => {
            report.ok(db.missing);
            return None;
        }
        StateFileState::Healthy => {
            report.ok(&format!("{label} is healthy"));
            return None;
        }
        StateFileState::Leftovers(left) => {
            let names: Vec<String> = left
                .iter()
                .filter_map(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .collect();
            (
                format!(
                    "{label} at {} is gone, but SQLite files it left are still there ({})",
                    path.display(),
                    left.iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                db.leftovers_skip.to_string(),
                "A fresh database created beside them could take an old write-ahead log for its \
                 own. Setting them aside renames them; nothing is deleted.",
                format!(
                    "Set them aside as {} so the core starts clean? [y/N] ",
                    names
                        .iter()
                        .map(|n| format!("{n}{{suffix}}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                "them",
            )
        }
        StateFileState::Damaged(why) => (
            format!("{label} at {} is damaged ({why})", path.display()),
            db.cant_use.to_string(),
            db.explained,
            SET_ASIDE_QUESTION.to_string(),
            "it",
        ),
        StateFileState::TooNew { found, known } => (
            format!(
                "{label} at {} is from a newer version of LILITH (schema {found}; this lil \
                 knows {known})",
                path.display()
            ),
            db.cant_use.to_string(),
            db.explained,
            SET_ASIDE_QUESTION.to_string(),
            "it",
        ),
        StateFileState::HotJournal => (
            format!(
                "{label} at {} still has a hot rollback journal after the recovery",
                path.display()
            ),
            db.cant_use.to_string(),
            db.explained,
            SET_ASIDE_QUESTION.to_string(),
            "it",
        ),
    };
    if !interactive {
        report.problem(&format!(
            "{what} — run lil doctor interactively to set {them} aside"
        ));
        return Some(skip);
    }
    // A running core holds the files open: nothing is offered while one does.
    if running {
        report.problem(&format!("{what} — {STOP_THE_CORE}"));
        return Some(skip);
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    say(&format!(
        "{}. Nothing has been changed. {explain}",
        capitalised(&what)
    ));
    if !ask(&question.replace("{suffix}", &set_aside_suffix(now))) {
        report.problem(&format!(
            "{what} — run lil doctor again and answer y to set {them} aside"
        ));
        return Some(skip);
    }
    // A core may have started while the question was on screen.
    if core_running(env) {
        report.problem(&format!("{what} — {STOP_THE_CORE}"));
        return Some(skip);
    }
    match set_aside_db(path, now) {
        Ok(moved) => {
            let names: Vec<String> = moved
                .iter()
                .filter_map(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .collect();
            report.fixed(&format!(
                "{what}; set aside as {}, and {}",
                names.join(", "),
                db.fresh
            ));
            // What it knew of backups went with it: when each workspace was last backed up,
            // and the marks of the drives whose sheet wasn't known to be seen (such a drive is
            // now listed as any other).
            if db.holds_marks && lists_backup_drives(env) {
                report.warning(BACKUP_TIMES_SET_ASIDE);
                report.warning(MARKS_SET_ASIDE);
            }
            None
        }
        Err(e) => {
            report.problem(&format!("{what}, and it couldn't be set aside: {e}"));
            Some(skip)
        }
    }
}

/// The first `warning:` after the suite database was set aside while `suite.toml` lists a
/// backup drive (Appendix L "`lil doctor`'s backup checks"): what the runs learned (the newest
/// backup of each workspace and drive) was in it, so the status says there are no backups yet
/// till the next one; nothing on the drives changed.
const BACKUP_TIMES_SET_ASIDE: &str = "LILITH no longer knows when it last backed up, so it says \
    there are no backups yet until your next one — any backups on your drives are still there.";

/// The second `warning:` after the suite database was set aside while `suite.toml` lists a backup
/// drive (Appendix L "`lil doctor`'s backup checks"): the marks of the drives whose recovery
/// sheet isn't known to have been seen were in it, so such a drive is listed as any other. All
/// drives share one password; a new one (and its sheet) comes only with an add once no drive
/// is left, and a remove deletes the password's entry, so the older backups need the old sheet.
const MARKS_SET_ASIDE: &str = "a backup drive may be listed whose recovery sheet you never got \
    — if you have the recovery sheet for your backup drives, there is nothing to do. If you \
    don't, remove every backup drive in the Backups panel, then add them again: the first one \
    you add shows a new sheet. If LILITH says a drive already holds backups, add it anyway. \
    Backups made before that can't be opened without the old sheet, so back up again \
    afterwards.";

/// The set-aside question for the database itself.
const SET_ASIDE_QUESTION: &str =
    "Set it aside as state.db{suffix} and start with a fresh database? [y/N] ";

/// What setting a damaged or newer suite database aside means, in plain words.
const SET_ASIDE_EXPLAINED: &str = "The core can't start with it. Setting it aside renames it \
    (and its -wal, -shm and -journal files); nothing is deleted. The core then starts with a \
    fresh database: idempotency records of earlier calls stay behind in the set-aside file.";

/// The same for a workspace's database.
const WORKSPACE_SET_ASIDE_EXPLAINED: &str = "The core can't open the workspace with it. Setting \
    it aside renames it (and its -wal, -shm and -journal files); nothing is deleted, and no \
    workspace file is touched. The core then makes a fresh one: the records of earlier calls \
    and of the files the suite last wrote stay behind in the set-aside file, so a file the \
    suite wrote may be reported once as changed outside it.";

/// What to do while a core still holds a state database.
const STOP_THE_CORE: &str = "a LILITH core is running and holds it open; stop it first \
    (lil core stop), then run lil doctor again";

/// Said before `workspace.doctor` when a backup drive is listed: its backup checks open each
/// drive's backups in turn, each in at most [`PROBE_CALLS`] restic calls of [`PROBE_SECS`]
/// (Appendix L "`lil doctor`'s backup checks").
fn backup_checks_line() -> String {
    let minutes = (PROBE_CALLS * PROBE_SECS).div_ceil(60);
    format!("Checking the backup drives\u{2026} (up to {minutes} minutes each)")
}

/// `workspace.doctor` with `args`, waited for as [`STILL_CHECKING`] says. Every call runs the
/// backup checks, so [`backup_checks_line`] goes before each one when a backup drive is listed
/// (`backup_drives`).
fn call_doctor(
    client: &BlockingClient,
    args: Map<String, Value>,
    backup_drives: bool,
) -> Result<Outcome<ToolOutput>, Exit> {
    say("Checking the workspace\u{2026}");
    if backup_drives {
        say(&backup_checks_line());
    }
    client
        .call_tool_while_answering("workspace.doctor", args, &mut || say(STILL_CHECKING))
        .map_err(cannot_run)
}

/// Said every 15 s ([`lil_client::waiting::STILL_EVERY`]) while a check runs, which on a slow PC
/// can take long: it is waited for as long as the core answers `core/ping`, and only a core that
/// stops answering ends the doctor (exit 2).
const STILL_CHECKING: &str = "Still checking\u{2026}";

/// Step 3: `workspace.doctor {fix: true}` in the default workspace and the `git_floor` check,
/// then the `core.autocrlf`, legacy-name, Claude Code rules and offer questions. The `claude.*` checks are left out when
/// Claude Code isn't here (`claude_here`).
fn workspace_checks(
    global: &GlobalArgs,
    interactive: bool,
    default: &Path,
    id: String,
    claude_here: bool,
    backup_drives: bool,
    report: &mut Report,
) -> Result<(), Exit> {
    let mut cfg = config(global, StartPolicy::StartIfNeeded)?;
    cfg.workspace = id;
    cfg.workspace_origin = Some(WorkspaceOrigin {
        path: default.to_path_buf(),
        source: WorkspaceSource::Default,
    });
    let client = match BlockingClient::connect(&cfg) {
        Ok(client) => client,
        Err(ClientError::NotRunning) => {
            report
                .ok("workspace checks skipped: no core runs, and --no-start forbids starting one");
            return Ok(());
        }
        Err(e) => return Err(cannot_run(e)),
    };
    let mut args = Map::new();
    args.insert("fix".into(), Value::Bool(true));
    let output = match call_doctor(&client, args, backup_drives)? {
        Outcome::Ok(output) => output,
        Outcome::Error { error } => return Err(cannot_run(error.message)),
        Outcome::PendingConfirmation(_) => {
            return Err(cannot_run(
                "workspace.doctor is waiting for a confirmation in the LILITH app.",
            ));
        }
    };
    let mut autocrlf_problem = false;
    let mut legacy_problem = false;
    let mut rules_missing = false;
    let mut offers: Vec<(String, String, bool)> = Vec::new();
    for check in output.structured["checks"].as_array().into_iter().flatten() {
        let state = check["state"].as_str().unwrap_or("problem");
        let detail = check["detail"].as_str().unwrap_or_default();
        let id = check["id"].as_str().unwrap_or_default();
        if id.starts_with(CLAUDE_CHECKS) && !claude_here {
            continue;
        }
        if id == CLAUDE_RULES_CHECK && state == "info" {
            rules_missing = true;
        }
        if check["id"] == AUTOCRLF_CHECK && state == "problem" {
            autocrlf_problem = true;
        }
        if check["id"] == LEGACY_CHECK && state == "problem" {
            legacy_problem = true;
        }
        if let Some(offer) = check["offer"].as_str() {
            offers.push((id.to_string(), offer.to_string(), state == "problem"));
        }
        report.line(state, detail);
    }
    run_check(&client, GIT_FLOOR_CHECK, report)?;
    if autocrlf_problem && interactive {
        say(
            "Git converts line endings of text files outside projects/ because core.autocrlf \
             is set (often by the git installer, for every repository). lil can set \
             core.autocrlf=false in this repository's own config; your other repositories keep \
             their setting.",
        );
        if ask("Set core.autocrlf=false for this repository only? [y/N] ") {
            match set_repo_autocrlf_false(default) {
                Ok(()) => {
                    // The problem printed above is resolved.
                    report.problems -= 1;
                    report.fixed("core.autocrlf set to false for this repository only");
                }
                Err(e) => report.problem(&format!(
                    "core.autocrlf couldn't be set: {e} — run git config --local core.autocrlf \
                     false in the workspace yourself"
                )),
            }
        }
    }
    if legacy_problem && interactive {
        legacy_names(&client, backup_drives, report)?;
    }
    if rules_missing && interactive {
        claude_rules(&client, backup_drives, report)?;
    }
    if interactive {
        for (id, offer, problem) in &offers {
            offered_fix(&client, backup_drives, report, id, offer, *problem)?;
        }
    }
    Ok(())
}

/// The question for a check that names an offer (ARCH-086): only a `y` lists the offer, and
/// the check's line from that call answers the line printed before (`problem` when it was a
/// problem). Offers this `lil` doesn't know are not asked about.
fn offered_fix(
    client: &BlockingClient,
    backup_drives: bool,
    report: &mut Report,
    id: &str,
    offer: &str,
    problem: bool,
) -> Result<(), Exit> {
    let (explain, question) = match offer {
        "lfs_baseline" => (
            "The workspace's .gitattributes lacks LILITH's LFS baseline block: the rows that \
             keep images, document chunks, thumbnails, 3D, audio, video, fonts and archives \
             under projects/ in Git LFS. Nothing has been changed. The core can append the \
             block; the rest of the file stays as it is.",
            "Add the LFS baseline block to .gitattributes? [y/N] ",
        ),
        "pre_commit" => (
            "The workspace's git repository has no pre-commit hook. Nothing has been changed. \
             LILITH's hook refuses a commit that stages a file over 50 MiB that isn't in Git \
             LFS (git config lilith.maxPlainBlobMiB sets another limit, 1 to 100 MiB); git \
             commit --no-verify skips it.",
            "Install the pre-commit size guard in .git\\hooks? [y/N] ",
        ),
        _ => return Ok(()),
    };
    say(explain);
    if !ask(question) {
        return Ok(());
    }
    let mut args = Map::new();
    args.insert("fix".into(), Value::Bool(true));
    args.insert("offers".into(), Value::Array(vec![Value::from(offer)]));
    let output = match call_doctor(client, args, backup_drives)? {
        Outcome::Ok(output) => output,
        Outcome::Error { error } => {
            report.problem(&format!(
                "{id} couldn't be fixed: {} — run lil doctor again",
                error.message
            ));
            return Ok(());
        }
        Outcome::PendingConfirmation(_) => {
            return Err(cannot_run(
                "workspace.doctor is waiting for a confirmation in the LILITH app.",
            ));
        }
    };
    for check in output.structured["checks"].as_array().into_iter().flatten() {
        if check["id"] == id {
            if problem {
                // The problem printed above is answered by this line.
                report.problems -= 1;
            }
            let state = check["state"].as_str().unwrap_or("problem");
            report.line(state, check["detail"].as_str().unwrap_or_default());
        }
    }
    Ok(())
}

/// The legacy-name question (owner question 1): only a `y` lists the offer, and the core then
/// renames through its store. The lines of the offer's legacy checks replace the problem.
fn legacy_names(
    client: &BlockingClient,
    backup_drives: bool,
    report: &mut Report,
) -> Result<(), Exit> {
    say(&format!(
        "This workspace still uses names from before LILITH's rename. Nothing has been changed. \
         The core can rename them: {LEGACY_WORKSPACE_FILE} becomes {WORKSPACE_FILE}, the \
         active-project hint is copied into {WORKSPACE_DIR}\\, and the old-style refs in asset \
         manifests are rewritten to lil://. Nothing is deleted: the {LEGACY_WORKSPACE_DIR}\\ \
         folder and every sealed version stay as they are."
    ));
    if !ask("Rename them now? [y/N] ") {
        return Ok(());
    }
    let mut args = Map::new();
    args.insert("fix".into(), Value::Bool(true));
    args.insert(
        "offers".into(),
        Value::Array(vec![Value::from("legacy_names")]),
    );
    let output = match call_doctor(client, args, backup_drives)? {
        Outcome::Ok(output) => output,
        Outcome::Error { error } => {
            report.problem(&format!(
                "the legacy names couldn't be renamed: {} — run lil doctor again",
                error.message
            ));
            return Ok(());
        }
        Outcome::PendingConfirmation(_) => {
            return Err(cannot_run(
                "workspace.doctor is waiting for a confirmation in the LILITH app.",
            ));
        }
    };
    for check in output.structured["checks"].as_array().into_iter().flatten() {
        let Some(id) = check["id"]
            .as_str()
            .filter(|id| id.starts_with(LEGACY_CHECKS))
        else {
            continue;
        };
        if id == LEGACY_CHECK {
            // The problem printed above is answered by this line.
            report.problems -= 1;
        }
        let state = check["state"].as_str().unwrap_or("problem");
        report.line(state, check["detail"].as_str().unwrap_or_default());
    }
    Ok(())
}

/// `text` with its first letter upper-cased.
fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// On a test channel only, `LIL_TEST_DOCTOR_STDIN=1` lets a test answer through a pipe.
pub(super) fn piped_answers_allowed() -> bool {
    std::env::var(ENV_CHANNEL).is_ok_and(|c| c.starts_with("test-"))
        && std::env::var(ENV_TEST_DOCTOR_STDIN).is_ok_and(|v| v == "1")
}

/// Writes `text` and a line end to stderr.
fn say(text: &str) {
    let mut err = io::stderr().lock();
    let _ = writeln!(err, "{text}");
    let _ = err.flush();
}

/// Asks `question` on stderr and reads one line from stdin: `true` only for `y` or `yes` (any
/// case). An empty answer, end of input or a read error is no. When stdin is not a terminal
/// the answer is no without reading it, so a `y` piped in by a program (an agent's
/// `echo y | lil doctor`) never answers (ruling P3-R28); only on a test channel does
/// `LIL_TEST_DOCTOR_STDIN=1` let tests answer through a pipe.
fn ask(question: &str) -> bool {
    {
        let mut err = io::stderr().lock();
        let _ = write!(err, "{question}");
        let _ = err.flush();
    }
    if !io::stdin().is_terminal() && !piped_answers_allowed() {
        say(
            "no — lil doctor takes its answers only from a person at a terminal, and its input \
             isn't one. Run lil doctor yourself in a terminal to answer.",
        );
        return false;
    }
    let mut answer = String::new();
    if io::stdin().lock().read_line(&mut answer).is_err() {
        return false;
    }
    let answer = answer.trim().to_ascii_lowercase();
    answer == "y" || answer == "yes"
}

// ---------------------------------------------------------------------------------------------
// Step 4: Claude Code (AI-114, AI-117, ARCH-104, ARCH-108; Appendix F).
// ---------------------------------------------------------------------------------------------

/// The plugin as Claude Code names it, `worldwright@lilith`: the plugin's name, then its
/// marketplace's.
const PLUGIN: &str = "worldwright@lilith";
/// The plugin's marketplace, as `plugin/.claude-plugin/marketplace.json` names it.
const MARKETPLACE: &str = "lilith";
/// The plugin version this suite ships.
const PLUGIN_VERSION: &str = "1.3.1";
/// The oldest Claude Code that honours the plugin hooks' `"onFailure": "block"` (ruling
/// P3-R30): an older one runs them as if a failure let the action through.
const MIN_CLAUDE_CODE: &str = "2.1.295";
/// How long one `claude` command may take.
const CLAUDE_LIMIT: Duration = Duration::from_secs(120);
/// The workspace check whose rules only the person may add.
const CLAUDE_RULES_CHECK: &str = "claude.rules";
/// The workspace checks only shown when Claude Code is here.
const CLAUDE_CHECKS: &str = "claude.";

/// `claude.exe` on `PATH`, when Claude Code is installed. On a test channel only one in this
/// executable's own folder (the test kit's fake) counts, so a test never runs a real Claude
/// Code (QA-040).
/// Step 5: the ComfyUI `pass_env` entries the engine scrub refuses or that can never match
/// (ruling P3-R31). Each is a `problem:` naming the entry and why; nothing is written. An entry
/// that is let through but looks like a key or token that isn't a hub token is a `warning:`
/// (ruling P3-R31b). When there are none (or no table), nothing is printed, so the check is
/// silent on a healthy config.
fn comfy_pass_env(env: &Env, report: &mut Report) {
    for (entry, why) in comfy_pass_env_problems(env) {
        report.problem(&format!(
            "[engines.comfyui] pass_env entry {entry:?} is not let through: {why} — remove it \
             from pass_env in suite.toml"
        ));
    }
    for (entry, why) in comfy_pass_env_warnings(env) {
        report.warning(&format!(
            "[engines.comfyui] pass_env entry {entry:?} is let through, but {why} — keep it only \
             if a node needs it"
        ));
    }
}

fn find_claude(env: &Env) -> Option<PathBuf> {
    let claude = find_on_path("claude.exe")?;
    if matches!(env.channel(), Channel::Test(_)) {
        let own = current_exe_dir().ok()?;
        let dir = claude.parent()?;
        if folder_key(dir) != folder_key(&own) {
            return None;
        }
    }
    Some(claude)
}

/// The folders the running channel trusts for `lil-mcp.exe` and `lil.exe` (ARCH-047), and the
/// one whose paths the doctor names: `%LOCALAPPDATA%\LILITH\bin\` (or the install folder) on
/// stable, the build folder otherwise.
fn trusted_folders(env: &Env) -> Option<(Vec<PathBuf>, PathBuf)> {
    match env.install_dir() {
        Some(install) => {
            let bin = env.local_dir().join("bin");
            Some((vec![bin.clone(), install], bin))
        }
        None => {
            let own = current_exe_dir().ok()?;
            Some((vec![own.clone()], own))
        }
    }
}

/// The plugin's marketplace folder in the checkout this `lil` was built from.
fn marketplace_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("plugin")
}

/// Runs `claude <args>` (the profile is the one `CLAUDE_CONFIG_DIR` names, or the default
/// folder when it isn't set: the doctor never sets it, AI-089). `Err` says what went wrong.
fn run_claude(claude: &Path, args: &[&str]) -> Result<String, String> {
    let os: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    let cwd = claude.parent().unwrap_or(Path::new("."));
    let shown = format!("claude {}", args.join(" "));
    match run_hidden(claude, &os, cwd, &[], CLAUDE_LIMIT) {
        Ok(out) if out.code == Some(0) => Ok(out.stdout),
        Ok(out) => Err(format!(
            "`{shown}` failed ({}): {}",
            out.code.map_or_else(
                || "it ran too long".to_string(),
                |c| format!("exit code {c}")
            ),
            out.stderr.trim()
        )),
        Err(e) => Err(format!("`{shown}` couldn't run: {e}")),
    }
}

/// The plugin's name (before the `@`), which another marketplace's copy shares.
fn plugin_name() -> &'static str {
    PLUGIN.split_once('@').map_or(PLUGIN, |(name, _)| name)
}

/// The folder an already added marketplace [`MARKETPLACE`] comes from, when it isn't `source`
/// (`claude plugin marketplace list --json`). A list that can't be read counts as none.
fn marketplace_elsewhere(claude: &Path, source: &Path) -> Option<String> {
    let listed = run_claude(claude, &["plugin", "marketplace", "list", "--json"]).ok()?;
    let markets: Vec<Value> = serde_json::from_str(listed.trim()).ok()?;
    let ours = markets.iter().find(|m| m["name"] == MARKETPLACE)?;
    let from = ours["path"]
        .as_str()
        .or_else(|| ours["url"].as_str())
        .or_else(|| ours["repo"].as_str())
        .unwrap_or("another source");
    (folder_key(Path::new(from)) != folder_key(source)).then(|| from.to_string())
}

/// `a` is an older version than `b` (dotted numbers; anything else counts as older).
fn older(a: &str, b: &str) -> bool {
    let parse = |v: &str| -> Option<Vec<u64>> { v.split('.').map(|p| p.parse().ok()).collect() };
    match (parse(a), parse(b)) {
        (Some(a), Some(b)) => a < b,
        _ => true,
    }
}

/// Step 4.
fn claude_code(env: &Env, claude: Option<&Path>, interactive: bool, report: &mut Report) {
    let Some(claude) = claude else {
        report.ok("Claude Code (claude.exe) isn't on PATH; Claude Code checks skipped");
        return;
    };
    report.ok(&format!("Claude Code: {}", claude.display()));
    claude_version(claude, report);
    if plugin(claude, interactive, report) {
        hooks_file(claude, report);
        plugin_options(env, report);
    }
    skills_inventory(report);
}

/// `claude --version` (`2.1.296 (Claude Code)`): one older than [`MIN_CLAUDE_CODE`], or one
/// that can't be read, is a problem naming the update step (ruling P3-R30).
fn claude_version(claude: &Path, report: &mut Report) {
    let read = run_claude(claude, &["--version"]).and_then(|out| {
        let version = out
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_string();
        let dotted = !version.is_empty()
            && version
                .split('.')
                .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
        if dotted {
            Ok(version)
        } else {
            Err(format!("`claude --version` printed {:?}", out.trim()))
        }
    });
    let version = match read {
        Ok(version) => version,
        Err(e) => {
            report.problem(&format!(
                "the Claude Code version can't be read: {e} — the plugin's hooks need Claude \
                 Code {MIN_CLAUDE_CODE} or later; update it with claude update"
            ));
            return;
        }
    };
    if older(&version, MIN_CLAUDE_CODE) {
        report.problem(&format!(
            "Claude Code {version} is older than {MIN_CLAUDE_CODE}, so a plugin hook that fails \
             doesn't block its action (\"onFailure\": \"block\") — update it with claude update, \
             then restart Claude Code"
        ));
    } else {
        report.ok(&format!("Claude Code {version}"));
    }
}

/// The plugin in the default profile: installed or updated in place only after `y`, never
/// removed. Whether it is (now) installed at this suite's version.
fn plugin(claude: &Path, interactive: bool, report: &mut Report) -> bool {
    let listed = match run_claude(claude, &["plugin", "list", "--json"]) {
        Ok(text) => text,
        Err(e) => {
            report.problem(&format!(
                "the Claude Code plugins can't be listed: {e} — check that Claude Code works"
            ));
            return false;
        }
    };
    let plugins: Vec<Value> = serde_json::from_str(listed.trim()).unwrap_or_default();
    let ours = plugins.iter().find(|p| p["id"] == PLUGIN);
    for p in &plugins {
        let Some(other) = p["id"].as_str() else {
            continue;
        };
        if other == PLUGIN || other.split('@').next() != Some(plugin_name()) {
            continue;
        }
        // Two enabled copies clash (the same skills and server names); the doctor never
        // removes a plugin, so it names the commands that do.
        let scope = p["scope"].as_str().unwrap_or("user");
        let place = p["projectPath"]
            .as_str()
            .map(|dir| format!(" in {dir}"))
            .unwrap_or_default();
        let detail = format!(
            "another copy of the plugin, {other} {}, is installed in the default Claude Code \
             profile ({scope} scope) and clashes with {PLUGIN} — lil doctor never removes a \
             plugin; remove it yourself{place} with claude plugin uninstall {other} --scope \
             {scope} (or turn it off with claude plugin disable {other} --scope {scope})",
            p["version"].as_str().unwrap_or("unknown")
        );
        if p["enabled"] == false {
            report.line("info", &detail);
        } else {
            report.problem(&detail);
        }
    }
    let update = match ours {
        None => false,
        Some(p) => {
            let version = p["version"].as_str().unwrap_or("unknown");
            if !older(version, PLUGIN_VERSION) {
                report.ok(&format!(
                    "the plugin {PLUGIN} {version} is installed in the default Claude Code profile"
                ));
                if p["enabled"] == false {
                    report.problem(&format!(
                        "the plugin {PLUGIN} is turned off in the default Claude Code profile — \
                         turn it on in Claude Code (/plugin)"
                    ));
                }
                return true;
            }
            true
        }
    };
    let what = match ours {
        None => format!("the plugin {PLUGIN} isn't installed in the default Claude Code profile"),
        Some(p) => format!(
            "the plugin {PLUGIN} in the default Claude Code profile is at {}; this suite's is \
             {PLUGIN_VERSION}",
            p["version"].as_str().unwrap_or("unknown")
        ),
    };
    if !interactive {
        report.problem(&format!(
            "{what} — run lil doctor in a terminal; it asks before it installs or updates it"
        ));
        return false;
    }
    let source = marketplace_dir();
    if !source
        .join(".claude-plugin")
        .join("marketplace.json")
        .is_file()
    {
        report.problem(&format!(
            "{what} — the plugin's files aren't at {}, so lil doctor can't install it",
            source.display()
        ));
        return false;
    }
    if let Some(other) = marketplace_elsewhere(claude, &source) {
        report.problem(&format!(
            "{what}, and the marketplace {MARKETPLACE} is already added from {other}, not from \
             {} — lil doctor doesn't change it; to use this suite's, run claude plugin \
             marketplace remove {MARKETPLACE} (that also uninstalls {PLUGIN} and its options), \
             then lil doctor again",
            source.display()
        ));
        return false;
    }
    let verb = if update { "Update" } else { "Install" };
    say(&format!(
        "{}. Nothing has been changed. lil doctor can add the plugin's marketplace ({}) to the \
         default Claude Code profile and {} {PLUGIN} {PLUGIN_VERSION} there with Claude Code's \
         own commands. It never removes a plugin, and it doesn't fill in the plugin's options: \
         you enter them in Claude Code.",
        capitalised(&what),
        source.display(),
        verb.to_lowercase()
    ));
    if !ask(&format!(
        "{verb} the plugin {PLUGIN} {PLUGIN_VERSION} in the default Claude Code profile? [y/N] "
    )) {
        report.problem(&format!(
            "{what} — run lil doctor again and answer y to {} it",
            verb.to_lowercase()
        ));
        return false;
    }
    let source = source.display().to_string();
    let mut steps: Vec<Vec<&str>> = vec![
        vec!["plugin", "marketplace", "add", &source],
        vec!["plugin", "install", PLUGIN],
    ];
    if update {
        // An install leaves an installed plugin as it is; the update brings it to this version.
        steps.push(vec!["plugin", "update", PLUGIN]);
    }
    for step in steps {
        if let Err(e) = run_claude(claude, &step) {
            report.problem(&format!("{what}, and {e} — run lil doctor again"));
            return false;
        }
    }
    report.fixed(&format!(
        "the plugin {PLUGIN} {PLUGIN_VERSION} is {} in the default Claude Code profile; it \
         loads in the next Claude Code session",
        if update { "updated" } else { "installed" }
    ));
    true
}

/// The plugin's options `lil_mcp_path` and `lil_path`, from the default profile's
/// `settings.json` (`pluginConfigs`): set, and pointing into a folder the running channel
/// trusts. The doctor only reads them; the person enters them in Claude Code (owner question 9,
/// ruling P3-R6).
fn plugin_options(env: &Env, report: &mut Report) {
    let Some((trusted, folder)) = trusted_folders(env) else {
        report.problem(
            "the folder lil runs from can't be found, so the plugin's options can't be checked",
        );
        return;
    };
    let profile = std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map_or_else(|| env.claude_default_profile_dir(), PathBuf::from);
    let settings: Value = std::fs::read_to_string(profile.join("settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    let options = &settings["pluginConfigs"][PLUGIN]["options"];
    let trusted: Vec<String> = trusted.iter().map(|d| folder_key(d)).collect();
    for (key, exe) in [("lil_mcp_path", "lil-mcp.exe"), ("lil_path", "lil.exe")] {
        let wanted = folder.join(exe);
        let enter = format!(
            "enter {} in that field (in Claude Code: /plugin, {}, its options)",
            wanted.display(),
            plugin_name()
        );
        let Some(value) = options[key].as_str().filter(|v| !v.trim().is_empty()) else {
            report.problem(&format!("the plugin's option {key} isn't set — {enter}"));
            continue;
        };
        let path = Path::new(value.trim());
        let in_trusted = path
            .parent()
            .is_some_and(|d| trusted.contains(&folder_key(d)));
        let named = path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(exe));
        if !(in_trusted && named) {
            report.problem(&format!(
                "the plugin's option {key} is {value}, which is not {exe} in a folder this \
                 channel trusts — {enter}"
            ));
        } else if !path.is_file() {
            report.problem(&format!(
                "the plugin's option {key} is {value}, which doesn't exist — build or install \
                 LILITH there, or {enter}"
            ));
        } else if key == "lil_path" && !hook_answers(path) {
            report.problem(&format!(
                "the plugin's option {key} is {value}, but `{value} hook pre-tool-use` doesn't \
                 answer ask for an `rm`, so the plugin's hooks don't guard tool calls — check \
                 that it is this channel's lil.exe, or {enter}"
            ));
        } else {
            report.ok(&format!("the plugin's option {key} is {value}"));
        }
    }
}

/// How long the hook check may take.
const HOOK_LIMIT: Duration = Duration::from_secs(30);

/// Whether `<lil> hook pre-tool-use` answers `ask` for a Bash `rm` (the hooks run, ruling
/// P3-R28).
fn hook_answers(lil: &Path) -> bool {
    use std::process::{Command, Stdio};
    let input = r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"rm -rf build"}}"#;
    let Ok(mut child) = Command::new(lil)
        .args(["hook", "pre-tool-use"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.as_bytes());
    }
    // The answer is a few hundred bytes, so the pipe never fills while it runs.
    let deadline = std::time::Instant::now() + HOOK_LIMIT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
    let mut text = String::new();
    if let Some(mut out) = child.stdout.take() {
        let _ = io::Read::read_to_string(&mut out, &mut text);
    }
    serde_json::from_str::<Value>(text.trim())
        .is_ok_and(|v| v["hookSpecificOutput"]["permissionDecision"] == "ask")
}

/// The installed plugin's `hooks/hooks.json`, when Claude Code reports where the plugin loads
/// from (`installPath`): a missing file means the hooks don't run.
fn hooks_file(claude: &Path, report: &mut Report) {
    let Ok(listed) = run_claude(claude, &["plugin", "list", "--json"]) else {
        return;
    };
    let plugins: Vec<Value> = serde_json::from_str(listed.trim()).unwrap_or_default();
    let Some(dir) = plugins
        .iter()
        .find(|p| p["id"] == PLUGIN)
        .and_then(|p| p["installPath"].as_str())
        .map(PathBuf::from)
        .filter(|d| d.is_absolute())
    else {
        return;
    };
    let hooks = dir.join("hooks").join("hooks.json");
    if hooks.is_file() {
        report.ok(&format!("the plugin's hooks are at {}", hooks.display()));
    } else {
        report.problem(&format!(
            "the installed plugin has no {}, so its hooks don't run — run lil doctor again and \
             answer y to update the plugin, or reinstall it in Claude Code (/plugin)",
            hooks.display()
        ));
    }
}

/// The plugin's skills that still write workspace files directly (ARCH-104), from its
/// `skills-inventory.toml`.
fn skills_inventory(report: &mut Report) {
    let file = marketplace_dir()
        .join(plugin_name())
        .join("skills-inventory.toml");
    let Some(table) = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
    else {
        report.line(
            "info",
            &format!(
                "the plugin's skills inventory ({}) can't be read; the check of skills writing \
                 workspace files directly is skipped",
                file.display()
            ),
        );
        return;
    };
    let direct = |kind: &str| -> Vec<&str> {
        table
            .get(kind)
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
            .filter(|s| s.get("writes_directly").and_then(toml::Value::as_bool) == Some(true))
            .filter_map(|s| s.get("name").and_then(toml::Value::as_str))
            .collect()
    };
    let (skills, agents) = (direct("skill"), direct("agent"));
    if skills.is_empty() && agents.is_empty() {
        report.ok("no plugin skill or agent writes workspace files directly");
        return;
    }
    let mut named = Vec::new();
    if !skills.is_empty() {
        named.push(format!("skills {}", skills.join(", ")));
    }
    if !agents.is_empty() {
        named.push(format!("agents {}", agents.join(", ")));
    }
    report.line(
        "info",
        &format!(
            "plugin skills and agents that still write workspace files directly: {} — while a \
             core runs, the suite's tools are the only writers; these move to them in the \
             skills port",
            named.join("; ")
        ),
    );
}

/// The Claude Code rules question (AI-114): only a `y` lists the offer, and the core then
/// writes the missing rules into the workspace's `.claude/settings.json` through its store.
fn claude_rules(
    client: &BlockingClient,
    backup_drives: bool,
    report: &mut Report,
) -> Result<(), Exit> {
    say(
        "The workspace's .claude/settings.json lacks Claude Code permission rules for the \
         suite's tools. Nothing has been changed. The core can add them: allow rules for the \
         tools that read and write, ask rules for the destructive and exec ones, in both names \
         Claude Code gives them. Rules already there, yours included, stay as they are.",
    );
    if !ask("Add the rules to .claude/settings.json? [y/N] ") {
        return Ok(());
    }
    let mut args = Map::new();
    args.insert("fix".into(), Value::Bool(true));
    args.insert(
        "offers".into(),
        Value::Array(vec![Value::from("claude_rules")]),
    );
    let output = match call_doctor(client, args, backup_drives)? {
        Outcome::Ok(output) => output,
        Outcome::Error { error } => {
            report.problem(&format!(
                "the Claude Code rules couldn't be added: {} — run lil doctor again",
                error.message
            ));
            return Ok(());
        }
        Outcome::PendingConfirmation(_) => {
            return Err(cannot_run(
                "workspace.doctor is waiting for a confirmation in the LILITH app.",
            ));
        }
    };
    for check in output.structured["checks"].as_array().into_iter().flatten() {
        if check["id"] == CLAUDE_RULES_CHECK {
            let state = check["state"].as_str().unwrap_or("problem");
            report.line(state, check["detail"].as_str().unwrap_or_default());
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Step 6: the notification setup (APP-020–022; P4a-R26; Appendix G "Activation and
// registration").
// ---------------------------------------------------------------------------------------------

/// The app the shortcut and the handlers open.
const APP_EXE: &str = "lil-image.exe";

/// Step 6: the AUMID shortcut, then the scheme and `.lilref` handlers, against the channel's
/// `lil-image.exe`: in the install folder on stable, else beside this `lil` (the folder the
/// core trusts apps from, and the one its notification path checks). Outside a test channel
/// nothing is offered while that app isn't there (plan 4a ruling, 2026-10-25), so a working
/// registration is never pointed at a missing exe.
fn notification_setup(global: &GlobalArgs, env: &Env, interactive: bool, report: &mut Report) {
    let Some(exe) = env
        .install_dir()
        .or_else(|| current_exe_dir().ok())
        .map(|dir| dir.join(APP_EXE))
    else {
        report.problem(
            "the folder lil runs from can't be found, so the Start-menu shortcut and the link \
             handlers can't be checked",
        );
        return;
    };
    if app_missing(matches!(env.channel(), Channel::Test(_)), &exe) {
        report.problem(&format!(
            "{APP_EXE} isn't at {}, so the Start-menu shortcut and the link handlers can't be \
             set up — build or install the app, then run lil doctor again",
            exe.display()
        ));
        return;
    }
    let parts = handler_parts(env, &exe);
    let wrote_shortcut = shortcut(env, &exe, &parts, interactive, report);
    let wrote_handlers = handlers(env, &exe, &parts, interactive, report);
    if wrote_shortcut || wrote_handlers {
        refresh_notification_path(global);
    }
}

/// Whether the setup is withheld because the app isn't there: never on a test channel, whose
/// registry root and Start-menu folder the shell never reads.
fn app_missing(test_channel: bool, exe: &Path) -> bool {
    !test_channel && !exe.is_file()
}

/// Explains `what` and asks `question`; `true` only for the person's `y`. Otherwise `what` is
/// a `problem:` saying how to `verb` `it` later; with `--non-interactive` nothing is asked.
fn offered(
    interactive: bool,
    report: &mut Report,
    what: &str,
    (verb, it): (&str, &str),
    explain: &str,
    question: &str,
) -> bool {
    if !interactive {
        report.problem(&format!(
            "{what} — run lil doctor in a terminal; it asks before it {verb}s {it}"
        ));
        return false;
    }
    say(&format!(
        "{}. Nothing has been changed. {explain}",
        capitalised(what)
    ));
    if !ask(question) {
        report.problem(&format!(
            "{what} — run lil doctor again and answer y to {verb} {it}"
        ));
        return false;
    }
    true
}

/// The AUMID shortcut: `ok:`, or a `problem:` created or repaired only after `y`. Whether it
/// was written. When another build holds the scheme, the question says that the link handlers
/// stay with it.
fn shortcut(
    env: &Env,
    exe: &Path,
    parts: &HandlerParts,
    interactive: bool,
    report: &mut Report,
) -> bool {
    let lnk = env.start_menu_shortcut();
    let lnk = lnk.display();
    let aumid = env.notification_aumid();
    let state = shortcut_state(env, exe);
    let what = match state {
        ShortcutState::Ok => {
            report.ok(&format!(
                "the Start-menu shortcut {lnk} carries LILITH's notification identity {aumid}"
            ));
            return false;
        }
        ShortcutState::Missing => format!(
            "the Start-menu shortcut {lnk} is missing, so Windows shows no LILITH notification"
        ),
        ShortcutState::WrongTarget => format!(
            "the Start-menu shortcut {lnk} doesn't open {}, so LILITH's notifications may not \
             show",
            exe.display()
        ),
        ShortcutState::WrongAumid => format!(
            "the Start-menu shortcut {lnk} doesn't carry LILITH's notification identity \
             {aumid}, so LILITH's notifications may not show"
        ),
        ShortcutState::WrongClsid => format!(
            "the Start-menu shortcut {lnk} or the registration of its notification identity \
             {aumid} is incomplete, so a notification you miss may not stay in the \
             notification centre"
        ),
    };
    let (verb, done) = if state == ShortcutState::Missing {
        ("create", "created")
    } else {
        ("repair", "repaired")
    };
    let mut explain = format!(
        "Windows shows an app's notifications only when a Start-menu shortcut carries the app's \
         notification identity. lil doctor can write {lnk}, opening {}, and register the \
         identity {aumid} for your user account under {}.",
        exe.display(),
        env.classes_root()
    );
    if let HandlerPart::OtherBuild(other) = &parts.scheme {
        let _ = write!(
            explain,
            " The {}: link handler stays with the other build, {}: lil doctor doesn't move it.",
            env.activation_scheme(),
            shown(&other.display().to_string())
        );
    }
    let question = format!("{} the Start-menu shortcut? [y/N] ", capitalised(verb));
    if !offered(
        interactive,
        report,
        &what,
        (verb, "it"),
        &explain,
        &question,
    ) {
        return false;
    }
    match write_shortcut(env, exe) {
        Ok(()) => {
            report.fixed(&format!(
                "the Start-menu shortcut {lnk} is {done}, with LILITH's notification identity \
                 {aumid}"
            ));
            true
        }
        Err(e) => {
            report.problem(&format!(
                "{what}, and it couldn't be written: {e} — run lil doctor again"
            ));
            false
        }
    }
}

/// The channel's scheme and `.lilref` handlers, each on its own (plan 4a ruling, 2026-10-25):
/// `ok:` for one that opens `exe`; a `warning:` for one another LILITH channel or build, or
/// another program, holds, which is kept; and one `problem:` for the missing ones and the stale
/// ones (a LILITH registration whose exe is gone), which are registered, and only they, after
/// `y`. Whether anything was written.
fn handlers(
    env: &Env,
    exe: &Path,
    parts: &HandlerParts,
    interactive: bool,
    report: &mut Report,
) -> bool {
    let scheme = env.activation_scheme();
    let shown_exe = exe.display();
    if parts.scheme == HandlerPart::Ok && parts.lilref == HandlerPart::Ok {
        report.ok(&format!(
            "the {scheme}: link and .lilref file handlers open {shown_exe}"
        ));
        return false;
    }
    let named = [
        (&parts.scheme, format!("the {scheme}: link handler")),
        (&parts.lilref, "the .lilref file handler".to_string()),
    ];
    for (part, name) in &named {
        match part {
            HandlerPart::Ok => report.ok(&format!("{name} opens {shown_exe}")),
            HandlerPart::OtherBuild(other) => report.warning(&format!(
                "{name} opens {}, not {shown_exe}: another LILITH channel or build holds it, \
                 and lil doctor leaves it as it is",
                shown(&other.display().to_string())
            )),
            HandlerPart::Foreign(holder) => report.warning(&format!(
                "{name} belongs to another program ({}), not to LILITH, and lil doctor leaves \
                 it as it is",
                shown(holder)
            )),
            HandlerPart::Missing | HandlerPart::Stale(_) => {}
        }
    }
    // Missing or stale: this channel's to write (a stale one is rewritten, never deleted).
    let (scheme_missing, lilref_missing) = (parts.scheme.writable(), parts.lilref.writable());
    let stale: Vec<String> = named
        .iter()
        .filter_map(|(part, name)| match part {
            HandlerPart::Stale(gone) => Some(format!(
                "{name} still names {}, which no longer exists",
                shown(&gone.display().to_string())
            )),
            _ => None,
        })
        .collect();
    let (subject, is, opens) = match (scheme_missing, lilref_missing) {
        (true, true) => (
            format!("the {scheme}: link and .lilref file handlers"),
            "aren't",
            format!("notification clicks, {scheme}: links and .lilref files open nothing"),
        ),
        (true, false) => (
            format!("the {scheme}: link handler"),
            "isn't",
            format!("notification clicks and {scheme}: links open nothing"),
        ),
        (false, true) => (
            "the .lilref file handler".to_string(),
            "isn't",
            ".lilref files open nothing".to_string(),
        ),
        (false, false) => return false,
    };
    let it = if scheme_missing && lilref_missing {
        "them"
    } else {
        "it"
    };
    let mut what = format!("{subject} {is} registered for {shown_exe}, so {opens}");
    if !stale.is_empty() {
        let _ = write!(what, " ({})", stale.join("; "));
    }
    let explain = format!(
        "lil doctor can register {it} for your user account under {}, opening {shown_exe}; a \
         handler held by another channel, build or program stays as it is.",
        env.classes_root()
    );
    let question = format!("Register {subject}? [y/N] ");
    if !offered(
        interactive,
        report,
        &what,
        ("register", it),
        &explain,
        &question,
    ) {
        return false;
    }
    let written = match (scheme_missing, lilref_missing) {
        (true, true) => register_handlers(env, exe),
        (true, false) => register_scheme(env, exe),
        _ => register_lilref(env, exe),
    };
    match written {
        Ok(()) => {
            let are = if it == "them" { "are" } else { "is" };
            report.fixed(&format!("{subject} {are} registered for {shown_exe}"));
            true
        }
        Err(e) => {
            report.problem(&format!(
                "{what}, and {it} couldn't be registered: {e} — run lil doctor again"
            ));
            false
        }
    }
}

/// After a write, a core that already runs reads its notification path again at once instead
/// of serving its 10 s cache (P4a-R33). None is started for it, and a failure changes nothing.
fn refresh_notification_path(global: &GlobalArgs) {
    let Ok(cfg) = config(global, StartPolicy::NoStart) else {
        return;
    };
    if let Ok(client) = BlockingClient::connect(&cfg) {
        let mut args = Map::new();
        args.insert("fresh".into(), Value::Bool(true));
        let _ = client.call_tool("desktop.get", args, None);
    }
}

// ---------------------------------------------------------------------------------------------
// Step 7: ComfyUI's environment, asset catalogue and models (ARCH-065, CORE-130, CORE-164).
// ---------------------------------------------------------------------------------------------

/// What each engine-environment warning ends with (Appendix G).
const ROLLBACK_HINT: &str = "Roll back with ComfyUI-Manager's snapshot restore or comfy-cli's \
                             version switch; the suite doesn't restore engines (CORE-166).";

/// Step 7, from a core that already ran when step 3 began (`core_was_running`): none is started
/// for it, and one step 3 has just started isn't read, since a core that has just started has
/// no engine reading yet. A core that can't be reached is a `problem:`, and the doctor goes on.
fn comfyui_engine(
    global: &GlobalArgs,
    env: &Env,
    core_was_running: bool,
    report: &mut Report,
) -> Result<(), Exit> {
    match comfyui_configured(env) {
        Some(true) => {}
        Some(false) => {
            report.ok(
                "ComfyUI isn't configured ([engines.comfyui] in suite.toml); its environment, \
                 asset catalogue and model checks are skipped",
            );
            return Ok(());
        }
        // Step 2 has said why `suite.toml` can't be used.
        None => return Ok(()),
    }
    let cfg = config(global, StartPolicy::NoStart)?;
    let client = match BlockingClient::connect(&cfg) {
        Ok(client) => client,
        Err(ClientError::NotRunning) => {
            report.line(
                "info",
                "no core runs, so ComfyUI's environment, asset catalogue and models aren't \
                 checked — start the core (lil status starts it), then run lil doctor again",
            );
            return Ok(());
        }
        Err(e) => {
            report.problem(&format!(
                "the running core can't be reached: {e} — ComfyUI's checks are skipped; run \
                 lil doctor again"
            ));
            return Ok(());
        }
    };
    if !core_was_running {
        report.line(
            "info",
            "the core has just started for the workspace checks, so it has no reading of \
             ComfyUI yet; ComfyUI's environment, asset catalogue and models are read once the \
             engine is ready — run lil doctor again shortly",
        );
        return Ok(());
    }
    match read(&client, "engines.environment") {
        Ok(view) => {
            for line in change_lines(&view) {
                report.warning(&line);
            }
        }
        Err(why) => report.line(
            "info",
            &format!("ComfyUI's environment can't be compared: {why}"),
        ),
    }
    let status = read(&client, "engines.status").unwrap_or(Value::Null);
    let catalogue = status["engines"]
        .as_array()
        .and_then(|e| e.iter().find(|e| e["engine"] == "comfyui"))
        .and_then(|e| e["asset_catalogue"].as_str());
    match catalogue {
        Some("on") => report.warning("ComfyUI's asset catalogue is on"),
        Some("off") => report.ok("ComfyUI's asset catalogue is off"),
        _ => report.line("info", "ComfyUI's asset catalogue is unknown"),
    }
    match read(&client, "models.report") {
        Ok(models) => report.line("info", &models_line(&models)),
        Err(why) => report.line(
            "info",
            &format!("models: the model report isn't available: {why}"),
        ),
    }
    Ok(())
}

/// A client of the core for the diagnostics checks, starting it if needed (unless
/// `--no-start`).
fn checks_client(global: &GlobalArgs) -> Result<BlockingClient, Exit> {
    let cfg = config(global, StartPolicy::StartIfNeeded)?;
    match BlockingClient::connect(&cfg) {
        Ok(client) => Ok(client),
        Err(ClientError::NotRunning) => Err(cannot_run(
            "no core runs, and --no-start forbids starting one",
        )),
        Err(e) => Err(cannot_run(e)),
    }
}

/// The structured result of `tool` called with `args`, waited for as [`STILL_CHECKING`] says; an
/// error result can't run the command.
fn checks_call(
    client: &BlockingClient,
    tool: &str,
    args: Map<String, Value>,
) -> Result<Value, Exit> {
    let answer = client.call_tool_while_answering(tool, args, &mut || say(STILL_CHECKING));
    match answer.map_err(cannot_run)? {
        Outcome::Ok(output) => Ok(output.structured),
        Outcome::Error { error } => Err(cannot_run(error.message)),
        Outcome::PendingConfirmation(_) => Err(cannot_run(format!(
            "{tool} is waiting for a confirmation in the LILITH app."
        ))),
    }
}

/// `lil doctor --list` (QA-108): every diagnostics check, one line each: its id, its code, when
/// it runs by itself, its severity and its fixes' ids, comma-separated (`-` for none).
pub(super) fn list(global: &GlobalArgs) -> Result<i32, Exit> {
    let client = checks_client(global)?;
    let listed = checks_call(&client, "diagnostics.checks", Map::new())?;
    for check in listed["checks"].as_array().into_iter().flatten() {
        let field = |name: &str| check[name].as_str().unwrap_or_default().to_string();
        let fixes: Vec<&str> = check["fixes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let _ = print_line(&format!(
            "{} {} {} {} {}",
            field("id"),
            field("code"),
            field("runs"),
            field("severity"),
            if fixes.is_empty() {
                "-".to_string()
            } else {
                fixes.join(",")
            }
        ));
    }
    Ok(EXIT_OK)
}

/// `lil doctor --check <id>` (QA-108): runs that diagnostics check alone, which changes
/// nothing, and prints `<state>: <detail>`; a `problem` exits 1, as `lil doctor` does.
pub(super) fn check(global: &GlobalArgs, id: &str) -> Result<i32, Exit> {
    let client = checks_client(global)?;
    say("Checking\u{2026}");
    let mut report = Report::default();
    run_check(&client, id, &mut report)?;
    Ok(if report.problems > 0 {
        EXIT_ERROR_RESULT
    } else {
        EXIT_OK
    })
}

/// Runs diagnostics check `id` through `client` (`diagnostics.check_run`), which changes
/// nothing, and reports `<state>: <detail>`.
fn run_check(client: &BlockingClient, id: &str, report: &mut Report) -> Result<(), Exit> {
    let mut args = Map::new();
    args.insert("id".into(), Value::String(id.to_string()));
    let ran = checks_call(client, "diagnostics.check_run", args)?;
    report.line(
        ran["check"]["state"].as_str().unwrap_or("problem"),
        ran["check"]["detail"].as_str().unwrap_or_default(),
    );
    Ok(())
}

/// Whether `suite.toml` has an `[engines.comfyui]` table; `None` when it can't be read or
/// parsed (step 2 reports that).
fn comfyui_configured(env: &Env) -> Option<bool> {
    let text = match env.read_suite_toml() {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Some(false),
        Err(_) => return None,
    };
    let table: toml::Table = text.parse().ok()?;
    Some(
        table
            .get("engines")
            .and_then(|e| e.get("comfyui"))
            .is_some_and(toml::Value::is_table),
    )
}

/// The structured result of the read tool `tool` called with `{}`, or why there is none.
fn read(client: &BlockingClient, tool: &str) -> Result<Value, String> {
    match client.call_tool(tool, Map::new(), None) {
        Ok(Outcome::Ok(output)) => Ok(output.structured),
        Ok(Outcome::Error { error }) => Err(error.message),
        Ok(Outcome::PendingConfirmation(_)) => Err("it waits for a confirmation".to_string()),
        Err(e) => Err(e.to_string()),
    }
}

/// One warning per `engines.environment` change (Appendix G "Engine environments"), each
/// ending with [`ROLLBACK_HINT`]. Names and versions are outside text ([`shown`]).
fn change_lines(view: &Value) -> Vec<String> {
    // The newer capture's day, so a repeated line is seen to be the same change.
    let when = view["captures"][0]["captured"]
        .as_str()
        .and_then(|at| at.get(..10))
        .filter(|day| {
            day.bytes().enumerate().all(|(i, b)| {
                if i == 4 || i == 7 {
                    b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            })
        })
        .map_or_else(String::new, |day| format!(" on {day}"));
    view["changes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            let text = |key: &str| c[key].as_str().map(shown);
            let (from, to) = (text("from"), text("to"));
            let node = c["what"] == "node";
            let subject = match c["what"].as_str() {
                Some("comfyui") => "ComfyUI".to_string(),
                Some("driver") => "the GPU driver".to_string(),
                _ => format!(
                    "the custom node {}",
                    text("name").unwrap_or_else(|| "(unnamed)".to_string())
                ),
            };
            let unknown = || "unknown".to_string();
            let how = match c["change"].as_str() {
                Some("added") if node => {
                    format!("{subject} ({}) was added", to.unwrap_or_else(unknown))
                }
                Some("removed") if node => {
                    format!("{subject} ({}) was removed", from.unwrap_or_else(unknown))
                }
                Some("added") => format!("{subject} is now known: {}", to.unwrap_or_else(unknown)),
                Some("removed") => format!(
                    "{subject} ({}) is no longer known",
                    from.unwrap_or_else(unknown)
                ),
                _ => format!(
                    "{subject} went from {} to {}",
                    from.unwrap_or_else(unknown),
                    to.unwrap_or_else(unknown)
                ),
            };
            format!(
                "ComfyUI's environment changed{when} (since the previous capture): {how}. \
                 {ROLLBACK_HINT}"
            )
        })
        .collect()
}

/// The `info:` counts of a `models.report` result (CORE-164): files, then each state, then
/// the registry entries no file has.
fn models_line(report: &Value) -> String {
    if report["refreshed"].is_null() {
        return "models: no inventory yet in this core run; it is taken when ComfyUI is ready"
            .to_string();
    }
    let models = report["models"].as_array().map_or(&[][..], Vec::as_slice);
    let count = |state: &str| {
        models
            .iter()
            .filter(|m| {
                m["states"]
                    .as_array()
                    .is_some_and(|s| s.iter().any(|v| v == state))
            })
            .count()
    };
    let files = models.len();
    let mut line = format!(
        "models: {files} file{} in {}\\models, {} orphan, {} duplicate, {} unknown family, {} \
         missing",
        if files == 1 { "" } else { "s" },
        shown(report["root"].as_str().unwrap_or_default()),
        count("orphan"),
        count("duplicate"),
        count("unknown_family"),
        report["missing"].as_array().map_or(0, Vec::len)
    );
    let unread = match report["registry"].as_str() {
        Some("ok") => None,
        Some("missing") => Some("registry/models.yaml isn't there"),
        Some("unreadable") => Some("registry/models.yaml can't be read"),
        Some("no_workspace") => Some("there is no default workspace"),
        _ => Some("the registry wasn't read"),
    };
    if let Some(why) = unread {
        let _ = write!(line, " ({why}, so no file is counted orphan or missing)");
    }
    line
}

/// Outside text (a folder name, a version, a path) as the doctor prints it: control,
/// text-direction and zero-width characters shown as `⟨U+XXXX⟩`, so none changes how the
/// terminal shows the line, and at most 200 characters, ending `…` when cut.
fn shown(text: &str) -> String {
    let mut out = String::new();
    for (i, c) in text.chars().enumerate() {
        if i == 200 {
            out.push('…');
            break;
        }
        let hidden = c.is_control()
            || matches!(
                c,
                '\u{200b}'..='\u{200f}'
                    | '\u{202a}'..='\u{202e}'
                    | '\u{2060}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{feff}'
            );
        if hidden {
            let _ = write!(out, "\u{27e8}U+{:04X}\u{27e9}", u32::from(c));
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A check's detail of several lines is still one line of `lil doctor`'s output.
    #[test] // spec: ARCH-086
    fn a_detail_of_several_lines_prints_on_one() {
        for (detail, printed) in [
            ("no orphans", "no orphans"),
            (
                "legacy names renamed:\na folder: .old\na ref: a.yaml",
                "legacy names renamed: a folder: .old; a ref: a.yaml",
            ),
            (
                "it never runs it.\r\nthe files: a.png",
                "it never runs it. the files: a.png",
            ),
        ] {
            assert_eq!(one_line(detail), printed);
        }
    }

    #[test] // spec: CORE-130
    fn each_kind_of_change_is_one_warning_with_the_hint() {
        let view = json!({"captures": [{"captured": "2026-10-24T12:00:00Z"}, {}], "changes": [
            {"what": "node", "name": "a_node", "from": "1.0 (abc)", "to": "1.1 (def)", "change": "changed"},
            {"what": "node", "name": "new\u{202e}node", "to": "2.0", "change": "added"},
            {"what": "node", "name": "old_node", "from": "0.9", "change": "removed"},
            {"what": "comfyui", "from": "aaa", "to": "bbb", "change": "changed"},
            {"what": "driver", "to": "581.57", "change": "added"},
        ]});
        let lines = change_lines(&view);
        let said = [
            "the custom node a_node went from 1.0 (abc) to 1.1 (def)",
            "the custom node new⟨U+202E⟩node (2.0) was added",
            "the custom node old_node (0.9) was removed",
            "ComfyUI went from aaa to bbb",
            "the GPU driver is now known: 581.57",
        ];
        assert_eq!(lines.len(), said.len(), "{lines:?}");
        for (line, said) in lines.iter().zip(said) {
            assert!(line.contains(said), "{line}");
            assert!(
                line.starts_with("ComfyUI's environment changed on 2026-10-24 (since"),
                "{line}"
            );
            assert!(line.ends_with(ROLLBACK_HINT), "{line}");
        }
        assert!(change_lines(&json!({"captures": [], "changes": []})).is_empty());
    }

    #[test] // spec: APP-022
    fn the_setup_waits_for_the_app_outside_test_channels() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join(APP_EXE);
        assert!(app_missing(false, &exe), "stable or dev without the app");
        assert!(
            !app_missing(true, &exe),
            "a test channel writes all the same"
        );
        std::fs::write(&exe, b"").unwrap();
        assert!(!app_missing(false, &exe));
    }

    #[test] // spec: CORE-164
    fn the_model_counts_say_when_the_registry_wasnt_read() {
        let report = json!({"root": r"C:\Comfy", "refreshed": "2026-10-25T10:00:00Z",
        "registry": "no_workspace", "missing": [],
        "models": [
            {"path": "a", "states": ["duplicate"]},
            {"path": "b", "states": ["duplicate", "unknown_family"]},
        ]});
        let line = models_line(&report);
        assert!(
            line.starts_with(
                r"models: 2 files in C:\Comfy\models, 0 orphan, 2 duplicate, 1 unknown family, 0 missing"
            ),
            "{line}"
        );
        assert!(line.contains("there is no default workspace"), "{line}");
        let none = json!({"root": r"C:\Comfy", "refreshed": null, "registry": "ok", "models": [], "missing": []});
        assert!(models_line(&none).contains("no inventory yet"));
    }
}
