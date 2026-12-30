//! `lil backup` (OPS-078; Appendix L "`lil backup`"): `status`, `run`, `list` and `restore` for
//! people, and restic's own `password-command`. `status`, `list` and `restore` take the global
//! flags as `lil call` does (they start a core unless `--no-start`, and with `--no-start` and
//! none running they do nothing and exit 0); `run` never starts one.
//!
//! **`status [--json]`** prints `backup.status`'s line, then one line per destination,
//! `<label>: <Last backup: <backup's name> (<when>), or No backups yet>; <connected or not
//! connected>`; `--json` prints the `backup.status` answer. Exit 0.
//!
//! **`run [--destination <id>]`** needs a running core and starts none: with none it says so
//! on stderr and exits 2. It reads the destinations from `backup.status` (`suite.toml`'s
//! order) and backs up to each in turn, or to the one named, with one `backup.run` job each. With
//! none named, while at least one drive is here, each one that is merely away is left out:
//! "<label>: not connected, so it was skipped." Every line names its destination: `<label>:
//! <phase>` at each phase of the job (its `phase` on `job:<id>`; "Getting ready" while it runs
//! with none yet), then "Backed up to <label>: <size> added.", "Partial backup to <label>: <n>
//! files could not be read:" and the files (`backup.status`'s `files_unread`, the only paths it
//! prints), or "<label>: <the error's
//! message>". Ctrl+C asks the core to cancel the job that runs (`job.cancel`; a refusal is said on
//! stderr, and the job is followed to its end), and a second
//! Ctrl+C ends `lil` at once. After a cancel, whether the job ended cancelled or kept the backup
//! of its first pass, no further destination is started, and the exit is 1. Otherwise exit 0
//! when the outcome of every destination it didn't skip is `ok`, 3 when one is partial and none
//! failed, else 1. With no destination, or an id that isn't one, the core's refusal goes to
//! stderr: exit 1.
//!
//! **`list <destination id>`** prints one line per backup, newest first, following every page:
//! `<short id>  Backup of <date>, <time>  <workspace id>`. A refusal (an unknown id, the drive
//! not connected, the password) goes to stderr: exit 1.
//!
//! **`restore <destination id> <backup id> [--path <workspace-relative>] --to <folder>`** takes
//! the global flags as `list` does. It restores the whole workspace, or the one file `--path`
//! names, with one `backup.restore` job, printing `Restoring: <phase>` at each of its phases,
//! then the result's words (Appendix L "Restoring"): "Restored <n> files (<size>) into
//! <folder>.", "<n> sealed files match their records.", and when some don't, "<n> files don't
//! match their records:" and each one's path in the folder, then "To use it, open the folder
//! workspace in it as a workspace." for the whole workspace, else "To bring something back, add
//! it through the Inbox or Save to project." Ctrl+C asks the core to cancel the job, as `run`
//! does. Exit 0, 3 when a file doesn't match its record, else 1: a refusal (the folder, the
//! backup, the drive) or a failed job goes to stderr.
//!
//! A backup's name is in local time, "Backup of 12 December, 14:03", with the year after the
//! month when it isn't this year; `<when>` and sizes are as the Backups panel shows them.
//!
//! **`reconnect`** takes back a drive that already holds LILITH backups, from your recovery
//! sheet. It needs a terminal: with `--non-interactive`, or with stdin not a console, it prints "lil
//! backup reconnect asks for your recovery sheet's password, so it needs a terminal." and exits
//! 2 (on a test channel, `LIL_TEST_DOCTOR_STDIN=1` lets a test answer through a pipe). It
//! starts a core unless `--no-start`, with no workspace; a core that doesn't share `backups.v1`
//! gets "This LILITH core is too old for lil backup reconnect. Update LILITH, then try again."
//! and exit 2. It lists what `backup/reconnectable` gives ("Backups found on:", then
//! "<n>) <volume label> (<root>), made <date>"), asks "Which drive? " when there is more than
//! one, then "Type the password from your recovery sheet (it isn't shown): ", read with no
//! echo, never from an argument, and hands it to `backup/reconnect`. "Reconnected <label> as a
//! backup drive." exits 0; the core's refusal goes to stderr and exits 1 (with "To use these
//! backups instead, …" after `backup.password_differs`), or 2 for `caller.not_allowed`; none
//! found is "No LILITH backups were found on a connected drive. Connect the backup drive, then
//! try again.", exit 1. The password is never logged or printed.
//!
//! **`password-command`** is what restic runs as its `--password-command` (Appendix L "The
//! password"); it is not for people. It never reads Credential Manager: it asks the running core
//! with `backup/password {destination}` over the channel's pipe, as a `cli` caller with no
//! workspace, never starting a core, and writes the answer and a line end to its standard
//! output, then exits 0. The core answers only when this process's parent is a restic it
//! started for an operation that is open. In every other case the command prints nothing, on
//! either stream, and exits 2: its standard output is a console (checked before anything else,
//! so the password can't reach a screen), no core runs, the core doesn't share `backups.v1`,
//! or the core refuses (`caller.not_allowed`). Another error outcome (no password on this PC,
//! a store that failed) prints nothing and exits 1. The password is never logged.

use std::collections::BTreeMap;
use std::io::{IsTerminal as _, Write};
use std::time::{Duration, UNIX_EPOCH};

use lil_client::blocking::{BlockingClient, Events};
use lil_client::{ClientConfig, ClientError, StartPolicy};
use lil_platform::{Clock as _, Env, SystemClock};
use lil_protocol::backup::{
    BACKUPS_CAPABILITY, BackupReconnectResult, BackupReconnectableResult, ReconnectableDrive,
};
use lil_protocol::codes::{BACKUP_PASSWORD_DIFFERS, CALLER_NOT_ALLOWED};
use lil_protocol::{CallerKind, EventKind, Outcome, ToolOutput};
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use super::{
    EXIT_CANNOT_RUN, EXIT_ERROR_RESULT, EXIT_OK, Exit, GlobalArgs, UnknownCwdWorkspace, cannot_run,
    config, connect,
};

/// `lil backup run`: a destination's backup is partial and none failed.
pub const EXIT_PARTIAL: i32 = 3;

/// `lil backup run` with no core running (Appendix L).
pub const NO_CORE: &str =
    "No LILITH core is running, and lil backup run starts none. Open LILITH, then run it again.";

/// How long `run` waits for the job's next event before it looks at Ctrl+C again.
const TICK: Duration = Duration::from_millis(200);
/// The topic of `backup_changed` (Appendix L).
const BACKUPS_TOPIC: &str = "backups";

/// What asking the core came to.
pub(crate) enum Asked {
    /// The password, for restic.
    Password(Zeroizing<String>),
    /// No core runs, the connection failed, or the core is too old to share `backups.v1`.
    CannotAsk,
    /// The core refused: this process isn't a restic's password command it started.
    Refused,
    /// Another error outcome.
    Failed,
}

/// `lil backup password-command <destination>` (module docs): exit code.
/// The global flags change nothing here: no workspace is named and no core is started.
pub fn password_command(_global: &GlobalArgs, destination: &str) -> i32 {
    let console = std::io::stdout().is_terminal();
    answer(console, || ask(destination), &mut std::io::stdout().lock())
}

/// Writes the password for restic, or nothing (module docs). `ask` is called only when stdout
/// isn't a console.
pub(crate) fn answer(console: bool, ask: impl FnOnce() -> Asked, out: &mut dyn Write) -> i32 {
    if console {
        return EXIT_CANNOT_RUN;
    }
    match ask() {
        Asked::Password(password) => {
            let mut line = Zeroizing::new(String::with_capacity(password.len() + 1));
            line.push_str(&password);
            line.push('\n');
            match out.write_all(line.as_bytes()).and_then(|()| out.flush()) {
                Ok(()) => EXIT_OK,
                Err(_) => EXIT_CANNOT_RUN,
            }
        }
        Asked::CannotAsk | Asked::Refused => EXIT_CANNOT_RUN,
        Asked::Failed => EXIT_ERROR_RESULT,
    }
}

/// Asks the running core of this process's channel, never starting one.
fn ask(destination: &str) -> Asked {
    let Ok(env) = Env::from_process() else {
        return Asked::CannotAsk;
    };
    let Ok(mut cfg) = ClientConfig::for_env(env, CallerKind::Cli) else {
        return Asked::CannotAsk;
    };
    cfg.start = StartPolicy::NoStart;
    cfg.non_interactive = true;
    let Ok(client) = BlockingClient::connect(&cfg) else {
        return Asked::CannotAsk;
    };
    if !client
        .hello()
        .capabilities
        .iter()
        .any(|c| c == BACKUPS_CAPABILITY)
    {
        return Asked::CannotAsk;
    }
    match client.backup_password(destination) {
        Ok(Outcome::Ok(result)) => Asked::Password(Zeroizing::new(result.password)),
        Ok(Outcome::Error { error }) if error.code == CALLER_NOT_ALLOWED.code => Asked::Refused,
        Ok(_) => Asked::Failed,
        Err(_) => Asked::CannotAsk,
    }
}

// ---------------------------------------------------------------------------------------------
// reconnect
// ---------------------------------------------------------------------------------------------

/// `lil backup reconnect` without a terminal (Appendix L).
pub const RECONNECT_NEEDS_TERMINAL: &str =
    "lil backup reconnect asks for your recovery sheet's password, so it needs a terminal.";
/// `lil backup reconnect` with a core that doesn't share `backups.v1` (Appendix L).
pub const RECONNECT_TOO_OLD: &str =
    "This LILITH core is too old for lil backup reconnect. Update LILITH, then try again.";
/// No repository to reconnect (Appendix L).
pub const RECONNECT_NONE_FOUND: &str =
    "No LILITH backups were found on a connected drive. Connect the backup drive, then try again.";
/// After `backup.password_differs` (Appendix L).
pub const RECONNECT_REMOVE_OTHERS: &str = "To use these backups instead, remove LILITH's other \
    backup drives in the Backups panel (their backups stay on them), then run lil backup \
    reconnect again.";

/// `lil backup reconnect` (module docs).
pub fn reconnect(global: &GlobalArgs) -> Result<i32, Exit> {
    let console = std::io::stdin().is_terminal() || super::doctor::piped_answers_allowed();
    if global.non_interactive || !console {
        return Err(cannot_run(RECONNECT_NEEDS_TERMINAL));
    }
    let cfg = config(global, lil_client::StartPolicy::StartIfNeeded)?;
    let client = BlockingClient::connect(&cfg).map_err(cannot_run)?;
    let clock = SystemClock::new();
    Ok(reconnect_with(
        &client,
        &mut Terminal,
        &Times::of(&clock),
        &mut std::io::stdout().lock(),
        &mut std::io::stderr().lock(),
    ))
}

/// What `reconnect` asks of the core: the client over the pipe, a fake in the tests.
pub(crate) trait Reconnect {
    /// Whether the core shares `backups.v1`.
    fn shares_backups(&self) -> bool;
    fn reconnectable(&self) -> Result<Outcome<BackupReconnectableResult>, String>;
    fn reconnect(
        &self,
        volume_guid: &str,
        repo_id: &str,
        password: &str,
    ) -> Result<Outcome<BackupReconnectResult>, String>;
}

impl Reconnect for BlockingClient {
    fn shares_backups(&self) -> bool {
        self.hello()
            .capabilities
            .iter()
            .any(|c| c == BACKUPS_CAPABILITY)
    }

    fn reconnectable(&self) -> Result<Outcome<BackupReconnectableResult>, String> {
        self.backup_reconnectable().map_err(|e| e.to_string())
    }

    fn reconnect(
        &self,
        volume_guid: &str,
        repo_id: &str,
        password: &str,
    ) -> Result<Outcome<BackupReconnectResult>, String> {
        self.backup_reconnect(volume_guid, repo_id, password)
            .map_err(|e| e.to_string())
    }
}

/// Where `reconnect` asks the person: the console, a script in the tests. `None` at the end of
/// the input.
pub(crate) trait Console {
    /// One line typed after `prompt`, shown as typed.
    fn line(&mut self, prompt: &str) -> Option<String>;
    /// One line typed after `prompt`, not shown.
    fn secret(&mut self, prompt: &str) -> Option<Zeroizing<String>>;
}

/// The console: the prompts on stderr; the password read with no echo. On a test channel with
/// `LIL_TEST_DOCTOR_STDIN=1` and stdin piped, both are read from stdin.
struct Terminal;

impl Terminal {
    fn read_line(prompt: &str) -> Option<Zeroizing<String>> {
        let mut err = std::io::stderr().lock();
        let _ = write!(err, "{prompt}").and_then(|()| err.flush());
        let mut line = Zeroizing::new(String::new());
        match std::io::stdin().read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(line),
        }
    }
}

impl Console for Terminal {
    fn line(&mut self, prompt: &str) -> Option<String> {
        Terminal::read_line(prompt).map(|l| l.trim().to_string())
    }

    fn secret(&mut self, prompt: &str) -> Option<Zeroizing<String>> {
        if std::io::stdin().is_terminal() {
            rpassword::prompt_password(prompt).ok().map(Zeroizing::new)
        } else {
            Terminal::read_line(prompt)
        }
    }
}

/// `reconnect` once connected (module docs): the exit code.
pub(crate) fn reconnect_with(
    core: &dyn Reconnect,
    console: &mut dyn Console,
    times: &Times<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let refused = |error: &lil_protocol::ErrorBody, err: &mut dyn Write| {
        say(err, &error_text(error));
        if error.code == CALLER_NOT_ALLOWED.code {
            EXIT_CANNOT_RUN
        } else {
            EXIT_ERROR_RESULT
        }
    };
    if !core.shares_backups() {
        say(err, RECONNECT_TOO_OLD);
        return EXIT_CANNOT_RUN;
    }
    let drives = match core.reconnectable() {
        Ok(Outcome::Ok(found)) => found.drives,
        Ok(Outcome::Error { error }) => return refused(&error, err),
        Ok(Outcome::PendingConfirmation(_)) => return EXIT_ERROR_RESULT,
        Err(e) => {
            say(err, &e);
            return EXIT_CANNOT_RUN;
        }
    };
    if drives.is_empty() {
        say(err, RECONNECT_NONE_FOUND);
        return EXIT_ERROR_RESULT;
    }
    say(out, "Backups found on:");
    for (n, drive) in drives.iter().enumerate() {
        say(out, &found_line(n + 1, drive, times));
    }
    let chosen = if drives.len() == 1 {
        &drives[0]
    } else {
        loop {
            let Some(answer) = console.line("Which drive? ") else {
                return EXIT_ERROR_RESULT;
            };
            if let Some(drive) = answer
                .parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(1))
                .and_then(|i| drives.get(i))
            {
                break drive;
            }
        }
    };
    let Some(password) =
        console.secret("Type the password from your recovery sheet (it isn't shown): ")
    else {
        return EXIT_ERROR_RESULT;
    };
    match core.reconnect(&chosen.volume_guid, &chosen.repo_id, &password) {
        Ok(Outcome::Ok(done)) => {
            say(
                out,
                &format!("Reconnected {} as a backup drive.", done.label),
            );
            EXIT_OK
        }
        Ok(Outcome::Error { error }) if error.code == BACKUP_PASSWORD_DIFFERS.code => {
            say(err, &error.message);
            say(err, RECONNECT_REMOVE_OTHERS);
            EXIT_ERROR_RESULT
        }
        Ok(Outcome::Error { error }) => refused(&error, err),
        Ok(Outcome::PendingConfirmation(_)) => EXIT_ERROR_RESULT,
        Err(e) => {
            say(err, &e);
            EXIT_CANNOT_RUN
        }
    }
}

/// "<n>) <volume label> (<root>), made <date>", the date in local time ("19 December 2026").
fn found_line(n: usize, drive: &ReconnectableDrive, times: &Times<'_>) -> String {
    let made = parse_utc(&drive.made).map_or_else(
        || drive.made.clone(),
        |at| {
            let (year, month, day) = civil_from_days((at + (times.offset)(at)).div_euclid(86_400));
            let month = usize::try_from(month - 1).map_or(MONTHS[0], |m| MONTHS[m.min(11)]);
            format!("{day} {month} {year}")
        },
    );
    format!("{n}) {} ({}), made {made}", drive.label, drive.root)
}

// ---------------------------------------------------------------------------------------------
// status, run and list
// ---------------------------------------------------------------------------------------------

/// `lil backup status [--json]` (module docs).
pub fn status(global: &GlobalArgs, json: bool) -> Result<i32, Exit> {
    let Some(client) = connect(global, UnknownCwdWorkspace::Fail)? else {
        return Ok(EXIT_OK);
    };
    let clock = SystemClock::new();
    show_status(
        &Live(client),
        json,
        &Times::of(&clock),
        &mut std::io::stdout().lock(),
        &mut std::io::stderr().lock(),
    )
}

/// `lil backup run [--destination <id>]` (module docs).
pub fn run(global: &GlobalArgs, destination: Option<&str>) -> Result<i32, Exit> {
    let never_start = GlobalArgs {
        workspace: global.workspace.clone(),
        non_interactive: global.non_interactive,
        no_start: true,
    };
    let Some(client) = connect(&never_start, UnknownCwdWorkspace::Fail)? else {
        return Err(cannot_run(NO_CORE));
    };
    // Without the handler Ctrl+C still ends `lil` (the job then runs on in the core).
    let _ = lil_platform::interrupt::catch_interrupts();
    let interrupted = || {
        let fired = lil_platform::interrupt::interrupted();
        if fired {
            // The cancel is asked for now: a second Ctrl+C ends `lil` at once.
            let _ = lil_platform::interrupt::release_interrupts();
        }
        fired
    };
    run_backups(
        &Live(client),
        destination,
        &interrupted,
        &mut std::io::stdout().lock(),
        &mut std::io::stderr().lock(),
    )
}

/// `lil backup list <destination id>` (module docs).
pub fn list(global: &GlobalArgs, destination: &str) -> Result<i32, Exit> {
    let Some(client) = connect(global, UnknownCwdWorkspace::Fail)? else {
        return Ok(EXIT_OK);
    };
    let clock = SystemClock::new();
    list_backups(
        &Live(client),
        destination,
        &Times::of(&clock),
        &mut std::io::stdout().lock(),
        &mut std::io::stderr().lock(),
    )
}

/// `lil backup restore <destination id> <backup id> [--path <path>] --to <folder>` (module
/// docs).
pub fn restore(
    global: &GlobalArgs,
    destination: &str,
    backup_id: &str,
    path: Option<&str>,
    to: &std::path::Path,
) -> Result<i32, Exit> {
    let to = std::path::absolute(to)
        .map_err(|e| cannot_run(format!("The folder to restore into can't be read: {e}")))?;
    let Some(client) = connect(global, UnknownCwdWorkspace::Fail)? else {
        return Ok(EXIT_OK);
    };
    let _ = lil_platform::interrupt::catch_interrupts();
    let interrupted = || {
        let fired = lil_platform::interrupt::interrupted();
        if fired {
            let _ = lil_platform::interrupt::release_interrupts();
        }
        fired
    };
    restore_backup(
        &Live(client),
        destination,
        backup_id,
        path,
        &to.display().to_string(),
        &interrupted,
        &mut std::io::stdout().lock(),
        &mut std::io::stderr().lock(),
    )
}

/// What `status`, `run` and `list` ask of the core: [`Live`] over the pipe, a fake in the
/// tests.
pub(crate) trait Core {
    /// Calls `tool` with `args` (a JSON object), under a new idempotency key.
    fn call(&self, tool: &str, args: Value) -> Result<Outcome<ToolOutput>, Exit>;
    /// Follows `job:<job_id>` from its first event.
    fn watch(&self, job_id: &str) -> Result<Box<dyn Watch + '_>, Exit>;
    /// Follows `backups` from now on.
    fn changes(&self) -> Result<Box<dyn Watch + '_>, Exit>;
}

/// The events of one topic.
pub(crate) trait Watch {
    /// The next event's data, waiting at most `within`.
    fn next(&mut self, within: Duration) -> Heard;
}

/// What [`Watch::next`] heard.
pub(crate) enum Heard {
    /// An event's or a snapshot's data.
    Event(Value),
    /// Nothing within the wait.
    Quiet,
    /// The events can no longer tell the job's state (the core asked for a reload, or went
    /// away): `job.wait` reads it instead.
    Lost,
}

struct Live(BlockingClient);

impl Core for Live {
    fn call(&self, tool: &str, args: Value) -> Result<Outcome<ToolOutput>, Exit> {
        let args = match args {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        self.0.call_tool(tool, args, None).map_err(cannot_run)
    }

    fn watch(&self, job_id: &str) -> Result<Box<dyn Watch + '_>, Exit> {
        let topic = format!("job:{job_id}");
        let events = self
            .0
            .subscribe(vec![topic.clone()], BTreeMap::from([(topic, 0)]))
            .map_err(cannot_run)?;
        Ok(Box::new(LiveWatch(events)))
    }

    fn changes(&self) -> Result<Box<dyn Watch + '_>, Exit> {
        let events = self
            .0
            .subscribe(vec![BACKUPS_TOPIC.to_string()], BTreeMap::new())
            .map_err(cannot_run)?;
        Ok(Box::new(LiveWatch(events)))
    }
}

struct LiveWatch<'a>(Events<'a>);

impl Watch for LiveWatch<'_> {
    fn next(&mut self, within: Duration) -> Heard {
        match self.0.next_within(within) {
            Ok(Some(event)) if event.kind == EventKind::ResyncRequired => Heard::Lost,
            Ok(Some(event)) => Heard::Event(event.data),
            Err(ClientError::Timeout) => Heard::Quiet,
            Ok(None) | Err(_) => Heard::Lost,
        }
    }
}

/// Now, and local time minus UTC at an instant, both in seconds.
pub(crate) struct Times<'a> {
    pub now: i64,
    pub offset: Box<dyn Fn(i64) -> i64 + 'a>,
}

impl<'a> Times<'a> {
    fn of(clock: &'a SystemClock) -> Times<'a> {
        let now = clock
            .utc_now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        Times {
            now,
            offset: Box::new(move |at: i64| {
                let at = UNIX_EPOCH + Duration::from_secs(u64::try_from(at).unwrap_or(0));
                i64::from(clock.local_offset_secs(at))
            }),
        }
    }
}

/// Writes `text` and a line end, and flushes: a line that can't be written is lost, as with
/// [`super::print_line`].
fn say(out: &mut dyn Write, text: &str) {
    let _ = writeln!(out, "{text}").and_then(|()| out.flush());
}

/// What follows an error's message, on a line of its own, when it carries restic's own text
/// (Appendix L "restic's exit codes").
const DETAILS: &str = "Details: ";

/// `message`, then a [`DETAILS`] line with `detail` when there is one.
fn with_details(message: &str, detail: Option<&str>) -> String {
    match detail.filter(|d| !d.is_empty()) {
        Some(detail) => format!("{message}\n{DETAILS}{detail}"),
        None => message.to_string(),
    }
}

/// `error`'s message, with its detail ([`with_details`]).
fn error_text(error: &lil_protocol::ErrorBody) -> String {
    with_details(
        &error.message,
        error.detail.as_ref().map(|d| d.text.as_str()),
    )
}

/// A finished job's error message, with its detail ([`with_details`]).
fn job_error(job: &Value) -> String {
    with_details(
        text(&job["error"]["message"]),
        job["error"]["detail"]["text"].as_str(),
    )
}

/// The message of an outcome that isn't `ok`, with its detail ([`with_details`]).
fn refusal(outcome: &Outcome<ToolOutput>) -> String {
    match outcome {
        Outcome::Error { error } => error_text(error),
        Outcome::PendingConfirmation(_) => {
            "The core asked for a confirmation, which lil backup doesn't give.".to_string()
        }
        Outcome::Ok(_) => String::new(),
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// `status` (module docs).
pub(crate) fn show_status(
    core: &dyn Core,
    json: bool,
    times: &Times<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<i32, Exit> {
    let answer = match core.call("backup.status", json!({}))? {
        Outcome::Ok(output) => output.structured,
        other => {
            say(err, &refusal(&other));
            return Ok(EXIT_ERROR_RESULT);
        }
    };
    if json {
        let text = serde_json::to_string_pretty(&answer)
            .map_err(|e| cannot_run(format!("Cannot print the core's answer: {e}")))?;
        say(out, &text);
    } else {
        for line in status_lines(&answer, times) {
            say(out, &line);
        }
    }
    Ok(EXIT_OK)
}

/// The status line, then one line per destination.
fn status_lines(answer: &Value, times: &Times<'_>) -> Vec<String> {
    let mut lines = vec![text(&answer["line"]).to_string()];
    for d in answer["destinations"].as_array().into_iter().flatten() {
        if d["checking"] == true {
            lines.push(format!(
                "{}: LILITH is checking this drive's backups.",
                text(&d["label"])
            ));
            continue;
        }
        let last = match d["last_ok"].as_str().and_then(parse_utc) {
            Some(at) => format!(
                "Last backup: {} ({})",
                backup_name(at, times),
                when(times.now - at)
            ),
            None => "No backups yet".to_string(),
        };
        let seen = if d["seen"].as_bool() == Some(true) {
            "connected"
        } else if d["backups_missing"] == true {
            "Connected, but its backups weren't found"
        } else {
            "not connected"
        };
        lines.push(format!("{}: {last}; {seen}", text(&d["label"])));
    }
    lines
}

/// How one destination's backup ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Ok,
    Partial,
    Failed,
    Cancelled,
}

/// `run` (module docs). `interrupted`: Ctrl+C came.
pub(crate) fn run_backups(
    core: &dyn Core,
    destination: Option<&str>,
    interrupted: &dyn Fn() -> bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<i32, Exit> {
    let answer = match core.call("backup.status", json!({}))? {
        Outcome::Ok(output) => output.structured,
        other => {
            say(err, &refusal(&other));
            return Ok(EXIT_ERROR_RESULT);
        }
    };
    // One LILITH is still checking (`checking`) is never backed up to.
    let listed: Vec<&Value> = answer["destinations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| d["checking"] != true)
        .filter(|d| destination.is_none_or(|named| d["id"] == named))
        .collect();
    // With none named, one that is merely away is skipped while another is here.
    let skip = destination.is_none() && listed.iter().any(|d| d["seen"] == true);
    let (away, wanted): (Vec<&Value>, Vec<&Value>) =
        listed.into_iter().partition(|d| skip && d["away"] == true);
    for d in away {
        let label = text(&d["label"]);
        say(out, &format!("{label}: not connected, so it was skipped."));
    }
    let targets: Vec<(String, String)> = wanted
        .into_iter()
        .map(|d| (text(&d["id"]).to_string(), text(&d["label"]).to_string()))
        .collect();
    if targets.is_empty() {
        // No destination, or none with the id named: the core's own refusal says which.
        let mut args = json!({});
        if let Some(named) = destination {
            args["destination"] = json!(named);
        }
        // Unnamed, a job that starts backs up every destination, each one's phases named only
        // by `backup_changed`: heard from before the job starts.
        let mut changes = match destination {
            None => Some(core.changes()?),
            Some(_) => None,
        };
        let started = core.call("backup.run", args)?;
        let Some(job_id) = job_of(&started) else {
            say(err, &refusal(&started));
            return Ok(EXIT_ERROR_RESULT);
        };
        // A destination added since the status was read: its run is out. Named, its phases go
        // under its label, read again (its id when unlisted). Unnamed, the job backs up every
        // destination: each phase goes under the destination its `backup_changed` names, and
        // there is one outcome line for each destination it covered.
        let every = destination.is_none();
        let (id, label) = named_or_first(core, destination)?;
        let job = follow(
            core,
            &job_id,
            &label,
            changes.as_deref_mut(),
            interrupted,
            out,
            err,
        )?;
        let parts = every_outcome(core, &job, &id, &label, every, out)?;
        if interrupted() {
            return Ok(EXIT_ERROR_RESULT);
        }
        return Ok(exit_code(&parts, parts.len()));
    }
    let mut parts = Vec::new();
    for (id, label) in &targets {
        if interrupted() || parts.last() == Some(&Part::Cancelled) {
            break;
        }
        let started = core.call("backup.run", json!({ "destination": id }))?;
        let part = match job_of(&started) {
            Some(job_id) => {
                let job = follow(core, &job_id, label, None, interrupted, out, err)?;
                ended(core, &job, id, label, out)?
            }
            None => {
                say(out, &format!("{label}: {}", refusal(&started)));
                Part::Failed
            }
        };
        parts.push(part);
    }
    if interrupted() {
        return Ok(EXIT_ERROR_RESULT);
    }
    Ok(exit_code(&parts, targets.len()))
}

/// The id and label of the destination `named`, else of the first one `backup.status` lists
/// that LILITH isn't still checking; the id (`named`, else "backup") for both when the status
/// doesn't list it.
fn named_or_first(core: &dyn Core, named: Option<&str>) -> Result<(String, String), Exit> {
    let listed = match core.call("backup.status", json!({}))? {
        Outcome::Ok(output) => output.structured["destinations"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|d| named.is_none_or(|n| d["id"] == n) && d["checking"] != true)
            .map(|d| (text(&d["id"]).to_string(), text(&d["label"]).to_string())),
        _ => None,
    };
    let fallback = named.unwrap_or("backup").to_string();
    Ok(listed.unwrap_or_else(|| (fallback.clone(), fallback)))
}

/// 0 when all `wanted` destinations were backed up whole, 3 when one is partial and none failed
/// or was left out, else 1.
fn exit_code(parts: &[Part], wanted: usize) -> i32 {
    if parts.len() < wanted
        || parts
            .iter()
            .any(|p| matches!(p, Part::Failed | Part::Cancelled))
    {
        EXIT_ERROR_RESULT
    } else if parts.contains(&Part::Partial) {
        EXIT_PARTIAL
    } else {
        EXIT_OK
    }
}

/// The job `backup.run` submitted.
fn job_of(started: &Outcome<ToolOutput>) -> Option<String> {
    match started {
        Outcome::Ok(output) => output.structured["job"]["job_id"]
            .as_str()
            .map(str::to_string),
        _ => None,
    }
}

/// Follows the job to its end, printing its phases under `label`, or, given the `backups`
/// topic's `changes`, the phases they name, under the destinations they name
/// ([`say_changes`]): the finished job.
fn follow(
    core: &dyn Core,
    job_id: &str,
    label: &str,
    mut changes: Option<&mut (dyn Watch + '_)>,
    interrupted: &dyn Fn() -> bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<Value, Exit> {
    let mut cancel_asked = false;
    let mut cancel_on_ctrl_c = |core: &dyn Core| -> Result<(), Exit> {
        if !cancel_asked && interrupted() {
            cancel_asked = true;
            // It ends cancelled, or, past its first pass, keeps that pass's backup. A refused
            // cancel (the job already ended, say) is said, and the job is followed to its end.
            let asked = core.call("job.cancel", json!({ "job_id": job_id }))?;
            if !matches!(asked, Outcome::Ok(_)) {
                say(err, &refusal(&asked));
            }
        }
        Ok(())
    };
    {
        let mut shown: Option<&str> = None;
        let mut said = Said {
            job: job_id.to_string(),
            ..Said::default()
        };
        let mut watch = core.watch(job_id)?;
        loop {
            cancel_on_ctrl_c(core)?;
            if let Some(changes) = changes.as_deref_mut() {
                say_changes(core, changes, &mut said, out)?;
            }
            match watch.next(TICK) {
                Heard::Event(data) => {
                    let Some(job) = summary_of(&data) else {
                        continue;
                    };
                    if changes.is_none()
                        && let Some(word) = phase_word(job)
                        && shown != Some(word)
                    {
                        say(out, &format!("{label}: {word}"));
                        shown = Some(word);
                    }
                    if is_final(job) {
                        break;
                    }
                }
                Heard::Quiet => {}
                Heard::Lost => break,
            }
        }
        // Each change is sent before the job's end.
        if let Some(changes) = changes {
            say_changes(core, changes, &mut said, out)?;
        }
    }
    // The whole job, its result and error included.
    let job = loop {
        cancel_on_ctrl_c(core)?;
        match core.call("job.wait", json!({ "job_id": job_id, "timeout_s": 1 }))? {
            Outcome::Ok(output) if output.structured["done"] == true => {
                break output.structured["job"].clone();
            }
            Outcome::Ok(_) => {}
            other => return Err(cannot_run(refusal(&other))),
        }
    };
    Ok(job)
}

/// A job summary in an event's data (`{kind: "status", job}`) or a snapshot (the summary).
fn summary_of(data: &Value) -> Option<&Value> {
    if data["job"].is_object() {
        Some(&data["job"])
    } else if data["job_id"].is_string() && data["status"].is_string() {
        Some(data)
    } else {
        None
    }
}

fn is_final(job: &Value) -> bool {
    matches!(
        job["status"].as_str(),
        Some("succeeded" | "failed" | "cancelled")
    )
}

/// The phase's words (Appendix L "Words"): its `phase`, or "Getting ready" while it runs with
/// none yet (a run's first phase, staging, isn't always reported).
fn phase_word(job: &Value) -> Option<&'static str> {
    match job["phase"].as_str() {
        Some(phase) => words_of(phase),
        None if job["status"] == "running" => Some("Getting ready"),
        None => None,
    }
}

/// The words of a phase key (Appendix L "Words"): the map the app's Jobs panel reads too.
fn words_of(phase: &str) -> Option<&'static str> {
    lil_protocol::words::job_phase_word(phase)
}

/// What [`say_changes`] said: of which job, the labels it read, and the destination and words
/// of its last line.
#[derive(Default)]
struct Said {
    job: String,
    labels: BTreeMap<String, String>,
    last: Option<(String, &'static str)>,
}

/// Prints the phases `changes` has heard so far, those of the `backup_changed` events of the
/// job `said.job` that name a destination and a phase (those of any other run, heard before
/// the job started, are passed over): each under that destination's label, read from
/// `backup.status` once for each destination (its id when unlisted), a line each time the
/// destination or the phase changes.
fn say_changes(
    core: &dyn Core,
    changes: &mut dyn Watch,
    said: &mut Said,
    out: &mut dyn Write,
) -> Result<(), Exit> {
    while let Heard::Event(data) = changes.next(Duration::ZERO) {
        let (Some(id), Some(words)) = (
            data["destination"].as_str(),
            data["phase"].as_str().and_then(words_of),
        ) else {
            continue;
        };
        if data["kind"] != "backup_changed"
            || data["job"] != said.job.as_str()
            || said
                .last
                .as_ref()
                .is_some_and(|(d, w)| d == id && *w == words)
        {
            continue;
        }
        if !said.labels.contains_key(id) {
            for d in listed(core)? {
                said.labels
                    .entry(text(&d["id"]).to_string())
                    .or_insert_with(|| text(&d["label"]).to_string());
            }
            said.labels
                .entry(id.to_string())
                .or_insert_with(|| id.to_string());
        }
        say(out, &format!("{}: {words}", said.labels[id]));
        said.last = Some((id.to_string(), words));
    }
    Ok(())
}

/// Prints how the finished `job` ended for `destination`.
fn ended(
    core: &dyn Core,
    job: &Value,
    destination: &str,
    label: &str,
    out: &mut dyn Write,
) -> Result<Part, Exit> {
    let error = job_error(job);
    match job["status"].as_str() {
        Some("succeeded") => {}
        Some("cancelled") => {
            say(out, &format!("{label}: {error}"));
            return Ok(Part::Cancelled);
        }
        _ => {
            say(out, &format!("{label}: {error}"));
            return Ok(Part::Failed);
        }
    }
    let rows = job["result"]["structured"]["results"].as_array();
    let row = rows
        .and_then(|rows| rows.iter().find(|r| r["destination"] == destination))
        .or_else(|| rows.and_then(|rows| rows.first()))
        .cloned()
        .unwrap_or(Value::Null);
    row_ended(core, &row, destination, label, out)
}

/// Prints the outcome of each destination a finished job covered (its result's rows, under
/// their labels from `backup.status`), or, for a job that failed or has no rows, its one line
/// as [`ended`] prints it under `label`.
///
/// A failed job carries no rows: when it backed up `every` destination, the destinations it
/// covered are those whose `last_run` began in its first second or later, each with its
/// `last_run`'s message (its code when it has none).
fn every_outcome(
    core: &dyn Core,
    job: &Value,
    destination: &str,
    label: &str,
    every: bool,
    out: &mut dyn Write,
) -> Result<Vec<Part>, Exit> {
    let rows = job["result"]["structured"]["results"]
        .as_array()
        .filter(|rows| job["status"] == "succeeded" && !rows.is_empty());
    if let Some(rows) = rows {
        let listed = listed(core)?;
        return rows
            .iter()
            .map(|row| {
                let id = text(&row["destination"]);
                row_ended(core, row, id, label_of(&listed, id), out)
            })
            .collect();
    }
    let started = text(&job["started"]);
    if every && job["status"] == "failed" && !started.is_empty() {
        let second = |t: &str| t.get(..19).unwrap_or(t).to_string();
        let covered: Vec<Value> = listed(core)?
            .into_iter()
            .filter(|d| {
                let at = text(&d["last_run"]["at"]);
                !at.is_empty() && second(at) >= second(started)
            })
            .collect();
        if !covered.is_empty() {
            for d in &covered {
                let last_run = &d["last_run"];
                let message = last_run["message"]
                    .as_str()
                    .or_else(|| last_run["code"].as_str())
                    .unwrap_or_default();
                let line = format!("{}: {message}", text(&d["label"]));
                say(out, &with_details(&line, last_run["detail"].as_str()));
            }
            return Ok(vec![Part::Failed; covered.len()]);
        }
    }
    Ok(vec![ended(core, job, destination, label, out)?])
}

/// `restore` (module docs). `interrupted`: Ctrl+C came.
#[allow(clippy::too_many_arguments)]
pub(crate) fn restore_backup(
    core: &dyn Core,
    destination: &str,
    backup_id: &str,
    path: Option<&str>,
    to: &str,
    interrupted: &dyn Fn() -> bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<i32, Exit> {
    let what = match path {
        Some(path) => json!({ "kind": "file", "path": path.replace('\\', "/") }),
        None => json!({ "kind": "workspace" }),
    };
    let started = core.call(
        "backup.restore",
        json!({ "destination": destination, "backup_id": backup_id, "what": what, "to": to }),
    )?;
    let Some(job_id) = job_of(&started) else {
        say(err, &refusal(&started));
        return Ok(EXIT_ERROR_RESULT);
    };
    let job = follow(core, &job_id, "Restoring", None, interrupted, out, err)?;
    if job["status"] != "succeeded" {
        say(err, &job_error(&job));
        return Ok(EXIT_ERROR_RESULT);
    }
    let result = &job["result"]["structured"];
    let count = |key: &str| result[key].as_u64().unwrap_or(0);
    say(
        out,
        &format!(
            "Restored {} ({}) into {}.",
            files_text(count("files")),
            size_text(count("bytes")),
            text(&result["folder"])
        ),
    );
    let verified = count("verified");
    say(
        out,
        &if verified == 1 {
            "1 sealed file matches its record.".to_string()
        } else {
            format!("{verified} sealed files match their records.")
        },
    );
    let mismatched: Vec<&str> = result["mismatched"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !mismatched.is_empty() {
        say(
            out,
            &if mismatched.len() == 1 {
                "1 file doesn't match its record:".to_string()
            } else {
                format!("{} files don't match their records:", mismatched.len())
            },
        );
        for path in &mismatched {
            say(out, path);
        }
    }
    say(
        out,
        if result["overlay"] == true {
            "To use it, open the folder workspace in it as a workspace."
        } else {
            "To bring something back, add it through the Inbox or Save to project."
        },
    );
    Ok(if result["outcome"] == "partial" {
        EXIT_PARTIAL
    } else {
        EXIT_OK
    })
}

/// "<n> files", "1 file" for one (Appendix L "Words").
fn files_text(n: u64) -> String {
    if n == 1 {
        "1 file".to_string()
    } else {
        format!("{n} files")
    }
}

/// The destinations `backup.status` lists now; none when it can't be read.
fn listed(core: &dyn Core) -> Result<Vec<Value>, Exit> {
    Ok(match core.call("backup.status", json!({}))? {
        Outcome::Ok(output) => output.structured["destinations"]
            .as_array()
            .cloned()
            .unwrap_or_default(),
        _ => Vec::new(),
    })
}

/// The label of the destination `id` among `listed`; `id` when it isn't listed.
fn label_of<'a>(listed: &'a [Value], id: &'a str) -> &'a str {
    listed
        .iter()
        .find(|d| d["id"] == id)
        .map_or(id, |d| text(&d["label"]))
}

/// Prints one result row's outcome for `destination` (Appendix L's lines).
fn row_ended(
    core: &dyn Core,
    row: &Value,
    destination: &str,
    label: &str,
    out: &mut dyn Write,
) -> Result<Part, Exit> {
    match row["outcome"].as_str() {
        Some("ok") => {
            let added = size_text(row["bytes_added"].as_u64().unwrap_or(0));
            say(out, &format!("Backed up to {label}: {added} added."));
            Ok(Part::Ok)
        }
        Some("partial") => {
            let count = row["partial_count"].as_u64().unwrap_or(1).max(1);
            let files = if count == 1 {
                "1 file".to_string()
            } else {
                format!("{count} files")
            };
            say(
                out,
                &format!("Partial backup to {label}: {files} could not be read:"),
            );
            let last_run = last_run(core, destination)?;
            for file in last_run["files_unread"].as_array().into_iter().flatten() {
                say(out, text(file));
            }
            Ok(Part::Partial)
        }
        _ => {
            let last_run = last_run(core, destination)?;
            let message = last_run["message"]
                .as_str()
                .or_else(|| row["code"].as_str())
                .unwrap_or_default();
            let line = format!("{label}: {message}");
            say(out, &with_details(&line, last_run["detail"].as_str()));
            Ok(Part::Failed)
        }
    }
}

/// `backup.status`'s `last_run` of `destination` (with its `files_unread`, as a `cli` caller
/// gets them), `null` when it can't be read.
fn last_run(core: &dyn Core, destination: &str) -> Result<Value, Exit> {
    let Outcome::Ok(output) = core.call("backup.status", json!({}))? else {
        return Ok(Value::Null);
    };
    Ok(output.structured["destinations"]
        .as_array()
        .and_then(|all| all.iter().find(|d| d["id"] == destination))
        .map_or(Value::Null, |d| d["last_run"].clone()))
}

/// `list` (module docs).
pub(crate) fn list_backups(
    core: &dyn Core,
    destination: &str,
    times: &Times<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<i32, Exit> {
    let mut cursor: Option<String> = None;
    loop {
        let mut args = json!({ "destination": destination });
        if let Some(cursor) = &cursor {
            args["cursor"] = json!(cursor);
        }
        let page = match core.call("backup.list", args)? {
            Outcome::Ok(output) => output.structured,
            other => {
                say(err, &refusal(&other));
                return Ok(EXIT_ERROR_RESULT);
            }
        };
        for row in page["backups"].as_array().into_iter().flatten() {
            say(out, &list_line(row, times));
        }
        match page["next_cursor"].as_str() {
            Some(next) => cursor = Some(next.to_string()),
            None => return Ok(EXIT_OK),
        }
    }
}

/// `<short id>  Backup of <date>, <time>  <workspace id>`, in columns: the short id is 8
/// characters wide.
fn list_line(row: &Value, times: &Times<'_>) -> String {
    let id = text(&row["id"]);
    let short = id.get(..8).unwrap_or(id);
    let time = text(&row["time"]);
    let name =
        parse_utc(time).map_or_else(|| format!("Backup of {time}"), |at| backup_name(at, times));
    match row["workspace"].as_str() {
        Some(ws) => format!("{short:<8}  {name}  {ws}"),
        None => format!("{short:<8}  {name}"),
    }
}

// ---------------------------------------------------------------------------------------------
// Words: times and sizes
// ---------------------------------------------------------------------------------------------

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// "Backup of 12 December, 14:03" in local time, with the year after the month when it isn't
/// this year's (Appendix L "Words").
fn backup_name(at: i64, times: &Times<'_>) -> String {
    let local = at + (times.offset)(at);
    let (year, month, day) = civil_from_days(local.div_euclid(86_400));
    let today = times.now + (times.offset)(times.now);
    let (this_year, ..) = civil_from_days(today.div_euclid(86_400));
    let secs = local.rem_euclid(86_400);
    let month = usize::try_from(month - 1).map_or(MONTHS[0], |m| MONTHS[m.min(11)]);
    let year = if year == this_year {
        String::new()
    } else {
        format!(" {year}")
    };
    format!(
        "Backup of {day} {month}{year}, {:02}:{:02}",
        secs / 3_600,
        secs / 60 % 60
    )
}

/// `<when>` (Appendix L "Words"): `secs` ago, in whole units rounded down.
fn when(secs: i64) -> String {
    let secs = secs.max(0);
    let (n, unit) = match secs {
        0..60 => return "just now".to_string(),
        60..3_600 => (secs / 60, "minute"),
        3_600..86_400 => (secs / 3_600, "hour"),
        _ => (secs / 86_400, "day"),
    };
    if n == 1 {
        format!("1 {unit} ago")
    } else {
        format!("{n} {unit}s ago")
    }
}

/// A size as the panels show one: GiB, MiB or KiB with at most one decimal, else bytes, the
/// whole part grouped by thousands ("1.5 GiB", "2 MiB", "1,000 B").
fn size_text(bytes: u64) -> String {
    for (size, unit) in [(1u64 << 30, "GiB"), (1 << 20, "MiB"), (1 << 10, "KiB")] {
        if bytes >= size {
            let (bytes, size) = (u128::from(bytes), u128::from(size));
            // Tenths, rounded half up.
            let tenths = (bytes * 20 + size) / (2 * size);
            let whole = group(u64::try_from(tenths / 10).unwrap_or(u64::MAX));
            return match tenths % 10 {
                0 => format!("{whole} {unit}"),
                tenth => format!("{whole}.{tenth} {unit}"),
            };
        }
    }
    format!("{} B", group(bytes))
}

/// `n` with a comma between each group of three digits.
fn group(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Unix seconds of `YYYY-MM-DDTHH:MM:SSZ`, the core's RFC 3339 in UTC; `None` for any other
/// text.
fn parse_utc(text: &str) -> Option<i64> {
    let b = text.as_bytes();
    if b.len() != 20 || [b[4], b[7], b[10], b[13], b[16], b[19]] != *b"--T::Z" {
        return None;
    }
    let num = |from: usize, to: usize| -> Option<i64> {
        let part = text.get(from..to)?;
        if part.bytes().all(|c| c.is_ascii_digit()) {
            part.parse().ok()
        } else {
            None
        }
    };
    let (y, m, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, mi, s) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    Some(days_from_civil(y, m, d) * 86_400 + h * 3_600 + mi * 60 + s)
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Hinnant's `days_from_civil`).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `(year, month 1–12, day 1–31)` of a day count since 1970-01-01 (Hinnant's
/// `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;

    use lil_protocol::ErrorBody;
    use lil_protocol::codes::{self, CodeSpec};

    use super::*;

    fn run(console: bool, asked: Asked) -> (i32, Vec<u8>, bool) {
        let mut out = Vec::new();
        let mut called = false;
        let code = answer(
            console,
            || {
                called = true;
                asked
            },
            &mut out,
        );
        (code, out, called)
    }

    /// Its output a console: nothing is printed, the core is never asked, exit 2.
    #[test] // spec: OPS-050
    fn password_command_prints_nothing_when_its_output_is_a_console() {
        let (code, out, called) = run(true, Asked::Password(Zeroizing::new("P".into())));
        assert_eq!(code, 2);
        assert!(out.is_empty());
        assert!(!called, "the core is not asked");
    }

    #[test] // spec: OPS-050
    fn the_password_goes_to_stdout_with_a_line_end() {
        let (code, out, called) = run(false, Asked::Password(Zeroizing::new("ABCD".into())));
        assert_eq!(
            (code, out.as_slice(), called),
            (0, b"ABCD\n".as_slice(), true)
        );
    }

    /// A refusal, no core or an old one: nothing printed, exit 2; another error: exit 1.
    #[test] // spec: OPS-050
    fn anything_else_prints_nothing() {
        for (asked, expected) in [
            (Asked::Refused, 2),
            (Asked::CannotAsk, 2),
            (Asked::Failed, 1),
        ] {
            let (code, out, _) = run(false, asked);
            assert_eq!(code, expected);
            assert!(out.is_empty());
        }
    }

    // -----------------------------------------------------------------------------------------
    // A scripted core, for what the end-to-end tests (`tests/backup_cli.rs`) can't do: Ctrl+C,
    // a job cancelled or refused at a chosen moment, and `list`'s pages and local times.
    // -----------------------------------------------------------------------------------------

    fn ok(structured: Value) -> Outcome<ToolOutput> {
        Outcome::Ok(ToolOutput {
            structured,
            artifacts: Vec::new(),
            summary_text: String::new(),
        })
    }

    fn error(code: &CodeSpec, message: &str) -> Outcome<ToolOutput> {
        Outcome::Error {
            error: ErrorBody::new(code, message, "t"),
        }
    }

    /// What one destination's job does: the events it sends, and the job as it ends.
    struct Script {
        events: Vec<Value>,
        end: Value,
    }

    fn job(id: &str, status: &str, phase: Option<&str>) -> Value {
        let mut job = json!({ "job_id": id, "status": status });
        if let Some(phase) = phase {
            job["phase"] = json!(phase);
        }
        job
    }

    fn event(job: Value) -> Value {
        json!({ "kind": "status", "job": job })
    }

    /// A job that runs through its phases and ends with one result row.
    fn backed_up(destination: &str, outcome: &str, bytes: u64, partial: u64) -> Script {
        let id = format!("j_{destination}");
        let mut end = job(&id, "succeeded", Some("retention"));
        end["result"] = json!({ "structured": { "results": [{
            "destination": destination, "outcome": outcome, "code": null,
            "backup_id": "b", "bytes_added": bytes, "partial_count": partial, "ms": 1
        }] } });
        Script {
            events: vec![
                event(job(&id, "queued", None)),
                event(job(&id, "running", None)),
                event(job(&id, "running", Some("backup"))),
                json!({ "kind": "progress", "value": 40, "max": 100 }),
                event(job(&id, "running", Some("second pass"))),
                event(job(&id, "running", Some("retention"))),
                event(end.clone()),
            ],
            end,
        }
    }

    /// A job that ends `status` (`failed` or `cancelled`) with `message`.
    fn unfinished(destination: &str, status: &str, message: &str) -> Script {
        let id = format!("j_{destination}");
        let mut end = job(&id, status, None);
        end["error"] = json!({ "code": "x", "message": message });
        Script {
            events: vec![event(job(&id, "running", None)), event(end.clone())],
            end,
        }
    }

    #[derive(Default)]
    struct Fake {
        status: RefCell<Value>,
        /// The jobs `backup.run` submits, in order.
        jobs: RefCell<VecDeque<Script>>,
        /// The job `watch` follows next.
        started: RefCell<Option<Script>>,
        /// `backup.run`'s refusal instead of a job, by the destination it names (`""`: none).
        refuse: RefCell<Vec<(String, Outcome<ToolOutput>)>>,
        ended: RefCell<BTreeMap<String, Value>>,
        calls: RefCell<Vec<(String, Value)>>,
        /// Ctrl+C comes once this many events were heard.
        interrupt_after: Cell<Option<usize>>,
        heard: Cell<usize>,
        /// The pages of `backup.list`, by cursor (`""` for the first).
        pages: RefCell<BTreeMap<String, Outcome<ToolOutput>>>,
        /// `job.cancel`'s refusal, when it refuses.
        refuse_cancel: RefCell<Option<Outcome<ToolOutput>>>,
        /// The status once `backup.run` started a job (a destination added meanwhile).
        status_after_run: RefCell<Option<Value>>,
        /// The `backups` topic's events, heard once `backup.run` was called.
        changes: RefCell<VecDeque<Value>>,
        /// Whether `backups` was followed before `backup.run` was called.
        changes_first: Cell<bool>,
    }

    struct FakeChanges<'a>(&'a Fake);

    impl Watch for FakeChanges<'_> {
        fn next(&mut self, _within: Duration) -> Heard {
            let ran = self.0.calls.borrow().iter().any(|(t, _)| t == "backup.run");
            match self.0.changes.borrow_mut().pop_front() {
                Some(data) if ran => Heard::Event(data),
                Some(data) => {
                    self.0.changes.borrow_mut().push_front(data);
                    Heard::Quiet
                }
                None => Heard::Quiet,
            }
        }
    }

    struct FakeWatch<'a> {
        events: VecDeque<Value>,
        heard: &'a Cell<usize>,
    }

    impl Watch for FakeWatch<'_> {
        fn next(&mut self, _within: Duration) -> Heard {
            match self.events.pop_front() {
                Some(data) => {
                    self.heard.set(self.heard.get() + 1);
                    Heard::Event(data)
                }
                None => Heard::Lost,
            }
        }
    }

    impl Core for Fake {
        fn call(&self, tool: &str, args: Value) -> Result<Outcome<ToolOutput>, Exit> {
            self.calls
                .borrow_mut()
                .push((tool.to_string(), args.clone()));
            Ok(match tool {
                "backup.status" => ok(self.status.borrow().clone()),
                "backup.run" | "backup.restore" => {
                    let named = text(&args["destination"]).to_string();
                    let refused = self.refuse.borrow().iter().position(|(d, _)| *d == named);
                    if let Some(i) = refused {
                        return Ok(self.refuse.borrow_mut().remove(i).1);
                    }
                    let script = self.jobs.borrow_mut().pop_front().expect("a scripted job");
                    let id = text(&script.end["job_id"]).to_string();
                    self.ended
                        .borrow_mut()
                        .insert(id.clone(), script.end.clone());
                    *self.started.borrow_mut() = Some(script);
                    if let Some(after) = self.status_after_run.borrow_mut().take() {
                        *self.status.borrow_mut() = after;
                    }
                    ok(json!({ "job": { "job_id": id, "status": "queued" } }))
                }
                "job.wait" => {
                    let id = text(&args["job_id"]);
                    ok(json!({ "job": self.ended.borrow()[id].clone(), "done": true }))
                }
                "job.cancel" => self
                    .refuse_cancel
                    .borrow_mut()
                    .take()
                    .unwrap_or_else(|| ok(json!({}))),
                "backup.list" => {
                    let cursor = text(&args["cursor"]).to_string();
                    self.pages
                        .borrow_mut()
                        .remove(&cursor)
                        .expect("a scripted page")
                }
                other => panic!("unexpected call {other}"),
            })
        }

        fn watch(&self, _job_id: &str) -> Result<Box<dyn Watch + '_>, Exit> {
            let script = self.started.borrow_mut().take().expect("a started job");
            Ok(Box::new(FakeWatch {
                events: script.events.into(),
                heard: &self.heard,
            }))
        }

        fn changes(&self) -> Result<Box<dyn Watch + '_>, Exit> {
            let ran = self.calls.borrow().iter().any(|(t, _)| t == "backup.run");
            self.changes_first.set(!ran);
            Ok(Box::new(FakeChanges(self)))
        }
    }

    impl Fake {
        fn with(destinations: &[(&str, &str)], jobs: Vec<Script>) -> Fake {
            let fake = Fake::default();
            *fake.status.borrow_mut() = json!({
                "state": "ok", "line": "Backed up 2 hours ago",
                "destinations": destinations.iter().map(|(id, label)| json!({
                    "id": id, "label": label, "seen": true, "last_ok": null, "last_run": null
                })).collect::<Vec<_>>(),
                "running": null,
            });
            *fake.jobs.borrow_mut() = jobs.into();
            fake
        }

        fn started(&self) -> Vec<String> {
            self.calls
                .borrow()
                .iter()
                .filter(|(tool, _)| tool == "backup.run")
                .map(|(_, args)| text(&args["destination"]).to_string())
                .collect()
        }

        fn cancels(&self) -> usize {
            self.calls
                .borrow()
                .iter()
                .filter(|(tool, _)| tool == "job.cancel")
                .count()
        }

        fn interrupted(&self) -> bool {
            self.interrupt_after
                .get()
                .is_some_and(|after| self.heard.get() >= after)
        }
    }

    /// A `backup_changed` of the run of `job` about `destination` in `phase`.
    fn change(job: &str, destination: Option<&str>, phase: Option<&str>) -> Value {
        json!({ "kind": "backup_changed", "state": "running", "line": "Backing up",
                "destination": destination, "phase": phase, "job": job })
    }

    /// The `changes` of the run of `job`: each destination in turn through `phases`, then the
    /// run's end.
    fn changes(fake: &Fake, job: &str, runs: &[(&str, &[&str])]) {
        let mut all: VecDeque<Value> = runs
            .iter()
            .flat_map(|(d, phases)| phases.iter().map(|p| change(job, Some(d), Some(p))))
            .collect();
        all.push_back(change(job, None, None));
        *fake.changes.borrow_mut() = all;
    }

    fn run_with(fake: &Fake, destination: Option<&str>) -> (i32, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_backups(
            fake,
            destination,
            &|| fake.interrupted(),
            &mut out,
            &mut err,
        )
        .unwrap_or_else(|Exit(code)| code);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    // -----------------------------------------------------------------------------------------
    // restore
    // -----------------------------------------------------------------------------------------

    /// A restore that runs through its phases and ends with `result`.
    fn restored(result: Value) -> Script {
        let id = "j_restore";
        let mut end = job(id, "succeeded", Some("overlay"));
        end["result"] = json!({ "structured": result });
        Script {
            events: vec![
                event(job(id, "running", Some("restore"))),
                json!({ "kind": "progress", "value": 40, "max": 100 }),
                event(job(id, "running", Some("verify"))),
                event(job(id, "running", Some("overlay"))),
                event(end.clone()),
            ],
            end,
        }
    }

    fn restore_with(fake: &Fake, path: Option<&str>) -> (i32, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = restore_backup(
            fake,
            "dst_00000001",
            "3c4f5e6d",
            path,
            r"D:\restored",
            &|| false,
            &mut out,
            &mut err,
        )
        .unwrap_or_else(|Exit(code)| code);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    /// The whole workspace: each phase's words, then the result's, exit 0.
    #[test] // spec: OPS-075, OPS-078
    fn a_restore_prints_its_phases_and_its_result() {
        let fake = Fake::with(
            &[],
            vec![restored(json!({
                "folder": r"D:\restored", "outcome": "ok", "files": 12, "bytes": 1536,
                "verified": 1, "mismatched": [], "overlay": true
            }))],
        );
        let (code, out, err) = restore_with(&fake, None);
        assert_eq!((code, err.as_str()), (EXIT_OK, ""));
        assert_eq!(
            out,
            "Restoring: Restoring files\nRestoring: Checking restored files\n\
             Restoring: Putting local data in place\n\
             Restored 12 files (1.5 KiB) into D:\\restored.\n\
             1 sealed file matches its record.\n\
             To use it, open the folder workspace in it as a workspace.\n"
        );
        assert_eq!(
            fake.calls.borrow()[0],
            (
                "backup.restore".to_string(),
                json!({
                    "destination": "dst_00000001", "backup_id": "3c4f5e6d",
                    "what": {"kind": "workspace"}, "to": r"D:\restored"
                })
            )
        );
    }

    /// One file, `\` read as `/`; a file that doesn't match its record is listed: exit 3.
    #[test] // spec: OPS-075, OPS-078
    fn a_mismatched_file_is_listed_and_exits_3() {
        let fake = Fake::with(
            &[],
            vec![restored(json!({
                "folder": r"D:\restored", "outcome": "partial", "files": 1, "bytes": 10,
                "verified": 0, "mismatched": ["workspace/projects/p/assets/a/v1/a.png"],
                "overlay": false
            }))],
        );
        let (code, out, _) = restore_with(&fake, Some(r"projects\p\assets\a\v1\a.png"));
        assert_eq!(code, EXIT_PARTIAL);
        assert!(
            out.ends_with(
                "Restored 1 file (10 B) into D:\\restored.\n\
                 0 sealed files match their records.\n\
                 1 file doesn't match its record:\n\
                 workspace/projects/p/assets/a/v1/a.png\n\
                 To bring something back, add it through the Inbox or Save to project.\n"
            ),
            "{out}"
        );
        assert_eq!(
            fake.calls.borrow()[0].1["what"],
            json!({"kind": "file", "path": "projects/p/assets/a/v1/a.png"})
        );
    }

    /// A refusal goes to stderr, and a failed job's message too: exit 1.
    #[test] // spec: OPS-075, OPS-078
    fn a_refused_or_failed_restore_exits_1() {
        let fake = Fake::with(&[], Vec::new());
        fake.refuse.borrow_mut().push((
            "dst_00000001".into(),
            error(
                &codes::PARAMS_INVALID,
                "That folder isn't empty. Pick an empty or new folder.",
            ),
        ));
        let (code, out, err) = restore_with(&fake, None);
        assert_eq!(code, EXIT_ERROR_RESULT);
        assert_eq!(out, "");
        assert_eq!(
            err,
            "That folder isn't empty. Pick an empty or new folder.\n"
        );

        let fake = Fake::with(
            &[],
            vec![unfinished(
                "restore",
                "failed",
                "That backup isn't on BLUE any more.",
            )],
        );
        let (code, _, err) = restore_with(&fake, None);
        assert_eq!(code, EXIT_ERROR_RESULT);
        assert!(
            err.ends_with("That backup isn't on BLUE any more.\n"),
            "{err}"
        );
    }

    /// restic's own text, an error's `detail`, follows its plain line on a "Details: "
    /// line, for a failed job and for a refusal; with none, there is no such line.
    #[test] // spec: OPS-076
    fn an_errors_detail_follows_on_a_details_line() {
        let mut failed = unfinished(
            "restore",
            "failed",
            "The backup tool stopped with an error. Details below.",
        );
        let detail = json!({ "text": "Fatal: it broke", "untrusted": true });
        failed.end["error"]["detail"] = detail.clone();
        for e in &mut failed.events {
            if e["job"]["error"].is_object() {
                e["job"]["error"]["detail"] = detail.clone();
            }
        }
        let fake = Fake::with(&[], vec![failed]);
        let (code, _, err) = restore_with(&fake, None);
        assert_eq!(code, EXIT_ERROR_RESULT);
        assert!(
            err.ends_with(
                "The backup tool stopped with an error. Details below.\nDetails: Fatal: it broke\n"
            ),
            "{err}"
        );

        let fake = Fake::with(&[], Vec::new());
        let mut refused = ErrorBody::new(
            &codes::BACKUP_TOOL,
            "Some backup data on BLUE is damaged.",
            "t",
        );
        refused.detail = Some(lil_protocol::Detail {
            text: "Fatal: repository contains errors".into(),
            untrusted: true,
        });
        fake.refuse
            .borrow_mut()
            .push(("dst_00000001".into(), Outcome::Error { error: refused }));
        let (_, _, err) = restore_with(&fake, None);
        assert_eq!(
            err,
            "Some backup data on BLUE is damaged.\nDetails: Fatal: repository contains errors\n"
        );
        assert_eq!(with_details("A line.", None), "A line.");
        assert_eq!(with_details("A line.", Some("")), "A line.");
    }

    // -----------------------------------------------------------------------------------------
    // run
    // -----------------------------------------------------------------------------------------

    /// A destination refused with no job (another run is out) says why on its line, as a failed
    /// one does: exit 1. (A test core can't hold a run out while `lil` starts another.)
    #[test] // spec: OPS-078
    fn a_refused_destination_says_why_on_its_line() {
        let fake = Fake::with(&[("dst_00000001", "BLUE")], Vec::new());
        fake.refuse.borrow_mut().push((
            "dst_00000001".into(),
            error(&codes::BACKUP_BUSY, "A backup is already running."),
        ));
        let (code, out, _) = run_with(&fake, None);
        assert_eq!(
            (code, out.as_str()),
            (1, "BLUE: A backup is already running.\n")
        );
    }

    /// A job that ends cancelled stops the run: the next destination is never started.
    #[test] // spec: OPS-078
    fn a_cancelled_job_starts_no_further_destination() {
        let fake = Fake::with(
            &[("dst_00000001", "BLUE"), ("dst_00000002", "RED")],
            vec![
                unfinished("dst_00000001", "cancelled", "The job was cancelled."),
                backed_up("dst_00000002", "ok", 1, 0),
            ],
        );
        let (code, out, _) = run_with(&fake, None);
        assert_eq!(code, 1, "{out}");
        assert!(out.ends_with("BLUE: The job was cancelled.\n"), "{out}");
        assert_eq!(fake.started(), ["dst_00000001"]);
    }

    /// A cancel the core refuses is said on stderr, and the job is followed to its end.
    #[test] // spec: OPS-078
    fn a_refused_cancel_is_said() {
        let fake = Fake::with(
            &[("dst_00000001", "BLUE")],
            vec![backed_up("dst_00000001", "ok", 7, 0)],
        );
        *fake.refuse_cancel.borrow_mut() = Some(error(
            &codes::PARAMS_INVALID,
            "job_id: the job has already ended.",
        ));
        fake.interrupt_after.set(Some(3));
        let (code, out, err) = run_with(&fake, None);
        assert_eq!(code, 1, "{out}");
        assert_eq!(err, "job_id: the job has already ended.\n");
        assert!(out.ends_with("Backed up to BLUE: 7 B added.\n"), "{out}");
    }

    /// A destination added between the status and the run: its job is followed under its label,
    /// read again, and a Ctrl+C during it exits 1.
    #[test] // spec: OPS-078
    fn a_destination_added_meanwhile_is_followed_under_its_label() {
        for ctrl_c in [false, true] {
            let fake = Fake::with(&[], vec![backed_up("dst_00000003", "ok", 1, 0)]);
            let mut after = fake.status.borrow().clone();
            after["destinations"] = json!([{ "id": "dst_00000003", "label": "GREEN" }]);
            *fake.status_after_run.borrow_mut() = Some(after);
            changes(
                &fake,
                "j_dst_00000003",
                &[("dst_00000003", &["staging", "backup"])],
            );
            if ctrl_c {
                fake.interrupt_after.set(Some(3));
            }
            let (code, out, _) = run_with(&fake, None);
            assert!(fake.changes_first.get());
            assert!(
                out.starts_with("GREEN: Getting ready\nGREEN: Backing up files\n"),
                "{out}"
            );
            assert!(out.ends_with("Backed up to GREEN: 1 B added.\n"), "{out}");
            assert_eq!((code, fake.cancels()), if ctrl_c { (1, 1) } else { (0, 0) });
        }
    }

    /// Unnamed, the job of destinations added between the status and the run backs up every one
    /// of them: one outcome line for each, and the exit code over all of them.
    #[test] // spec: OPS-076, OPS-078
    fn a_job_of_destinations_added_meanwhile_says_each_ones_outcome() {
        for (second, exit, last_line) in [
            (
                "failed",
                1,
                "RED: The backup drive RED isn't connected. Connect it, then back up again.",
            ),
            ("partial", 3, "<workspace>/a.png"),
        ] {
            let mut script = backed_up("dst_00000003", "ok", 1, 0);
            let row = json!({"destination": "dst_00000004", "outcome": second,
                             "partial_count": 1, "bytes_added": 0});
            for job in [&mut script.end, script.events.last_mut().unwrap()] {
                let job = if job["job"].is_object() {
                    &mut job["job"]
                } else {
                    job
                };
                job["result"]["structured"]["results"]
                    .as_array_mut()
                    .unwrap()
                    .push(row.clone());
            }
            let fake = Fake::with(&[], vec![script]);
            let mut after = fake.status.borrow().clone();
            after["destinations"] = json!([
                { "id": "dst_00000003", "label": "GREEN" },
                { "id": "dst_00000004", "label": "RED", "last_run": {
                    "message": "The backup drive RED isn't connected. Connect it, then back up again.",
                    "files_unread": ["<workspace>/a.png"] } }
            ]);
            *fake.status_after_run.borrow_mut() = Some(after);
            let (code, out, _) = run_with(&fake, None);
            assert_eq!(code, exit, "{out}");
            let outcomes: Vec<&str> = out.lines().filter(|l| !l.starts_with("GREEN: ")).collect();
            assert_eq!(outcomes[0], "Backed up to GREEN: 1 B added.", "{out}");
            assert_eq!(outcomes.last().copied(), Some(last_line), "{out}");
            assert_eq!(
                outcomes.len(),
                if second == "partial" { 3 } else { 2 },
                "{out}"
            );
        }
    }

    /// Unnamed, a job of destinations added meanwhile shows each phase under the destination its
    /// `backup_changed` names, as it moves from one to the next; the job's own phases name none
    /// and print nothing.
    #[test] // spec: OPS-078
    fn its_phases_go_under_the_destination_that_runs() {
        let id = "j_race";
        let phase = |p: Option<&str>| event(job(id, "running", p));
        let mut end = job(id, "succeeded", Some("retention"));
        end["result"] = json!({ "structured": { "results": [
            { "destination": "dst_00000003", "outcome": "ok", "bytes_added": 1 },
            { "destination": "dst_00000004", "outcome": "ok", "bytes_added": 2 }
        ] } });
        let events = vec![phase(None), phase(Some("check")), event(end.clone())];
        let fake = Fake::with(&[], vec![Script { events, end }]);
        let mut after = fake.status.borrow().clone();
        after["destinations"] = json!([
            { "id": "dst_00000003", "label": "GREEN" },
            { "id": "dst_00000004", "label": "RED" }
        ]);
        *fake.status_after_run.borrow_mut() = Some(after);
        let phases: &[&str] = &["staging", "backup", "second pass", "retention"];
        changes(
            &fake,
            id,
            &[("dst_00000003", phases), ("dst_00000004", phases)],
        );
        // A change with no phase, and one that repeats the last, print nothing.
        fake.changes
            .borrow_mut()
            .insert(1, change(id, Some("dst_00000003"), None));
        fake.changes
            .borrow_mut()
            .insert(2, change(id, Some("dst_00000003"), Some("staging")));
        let (code, out, _) = run_with(&fake, None);
        assert_eq!(code, 0, "{out}");
        assert_eq!(
            out,
            "GREEN: Getting ready\nGREEN: Backing up files\nGREEN: Catching files that changed\n\
             GREEN: Removing old backups\nRED: Getting ready\nRED: Backing up files\n\
             RED: Catching files that changed\nRED: Removing old backups\n\
             Backed up to GREEN: 1 B added.\nBacked up to RED: 2 B added.\n"
        );
    }

    /// Unnamed, a destination `backup.status` doesn't list (removed meanwhile) has its phases
    /// under its id.
    #[test] // spec: OPS-078
    fn an_unlisted_destination_goes_under_its_id() {
        let fake = Fake::with(&[], vec![backed_up("dst_00000003", "ok", 1, 0)]);
        let mut after = fake.status.borrow().clone();
        after["destinations"] = json!([{ "id": "dst_00000003", "label": "GREEN" }]);
        *fake.status_after_run.borrow_mut() = Some(after);
        changes(
            &fake,
            "j_dst_00000003",
            &[
                ("dst_00000003", &["staging"]),
                ("dst_00000009", &["staging"]),
            ],
        );
        let (_, out, _) = run_with(&fake, None);
        assert!(
            out.starts_with("GREEN: Getting ready\ndst_00000009: Getting ready\n"),
            "{out}"
        );
    }

    /// Unnamed, the changes of an earlier run, heard before this job started, name another job:
    /// none of them is printed.
    #[test] // spec: OPS-078
    fn an_earlier_runs_changes_print_nothing() {
        let fake = Fake::with(&[], vec![backed_up("dst_00000003", "ok", 1, 0)]);
        let mut after = fake.status.borrow().clone();
        after["destinations"] = json!([
            { "id": "dst_00000003", "label": "GREEN" },
            { "id": "dst_00000004", "label": "RED" }
        ]);
        *fake.status_after_run.borrow_mut() = Some(after);
        changes(&fake, "j_dst_00000003", &[("dst_00000003", &["staging"])]);
        let earlier =
            ["retention", "check"].map(|p| change("j_earlier", Some("dst_00000004"), Some(p)));
        for (i, c) in earlier.into_iter().enumerate() {
            fake.changes.borrow_mut().insert(i, c);
        }
        fake.changes
            .borrow_mut()
            .insert(2, change("j_earlier", None, None));
        let (code, out, _) = run_with(&fake, None);
        assert_eq!(code, 0, "{out}");
        assert_eq!(
            out,
            "GREEN: Getting ready\nBacked up to GREEN: 1 B added.\n"
        );
    }

    /// Unnamed, a destination that fails in its checks ends on "Getting ready", and the next
    /// one, starting on the same words, still gets its own line.
    #[test] // spec: OPS-078
    fn the_next_destination_gets_its_line_on_the_same_words() {
        let id = "j_race";
        let mut end = job(id, "succeeded", Some("retention"));
        end["result"] = json!({ "structured": { "results": [
            { "destination": "dst_00000003", "outcome": "failed", "code": "backup.same_disk" },
            { "destination": "dst_00000004", "outcome": "ok", "bytes_added": 2 }
        ] } });
        let events = vec![
            event(job(id, "running", None)),
            event(job(id, "running", None)),
            event(job(id, "running", Some("backup"))),
            event(end.clone()),
        ];
        let fake = Fake::with(&[], vec![Script { events, end }]);
        let mut after = fake.status.borrow().clone();
        after["destinations"] = json!([
            { "id": "dst_00000003", "label": "GREEN",
              "last_run": { "message": "A backup can't live on the disk it protects" } },
            { "id": "dst_00000004", "label": "RED" }
        ]);
        *fake.status_after_run.borrow_mut() = Some(after);
        changes(
            &fake,
            id,
            &[
                ("dst_00000003", &["staging"]),
                ("dst_00000004", &["staging", "backup", "retention"]),
            ],
        );
        let (code, out, _) = run_with(&fake, None);
        assert_eq!(code, 1, "{out}");
        assert_eq!(
            out,
            "GREEN: Getting ready\nRED: Getting ready\nRED: Backing up files\n\
             RED: Removing old backups\nGREEN: A backup can't live on the disk it protects\n\
             Backed up to RED: 2 B added.\n"
        );
    }

    /// Unnamed, a job of destinations added meanwhile that backed up none fails with no rows:
    /// one line for each destination whose last run began with it, from that last run, exit 1.
    #[test] // spec: OPS-078
    fn when_every_destination_fails_each_says_why() {
        let mut script = unfinished("dst_00000003", "failed", "No backup was made.");
        for job in [
            &mut script.end,
            &mut script.events.last_mut().unwrap()["job"],
        ] {
            job["started"] = json!("2026-12-20T00:00:00.500Z");
        }
        let fake = Fake::with(&[], vec![script]);
        let mut after = fake.status.borrow().clone();
        let last_run =
            |at: &str, message: &str| json!({ "at": at, "outcome": "failed", "message": message });
        after["destinations"] = json!([
            { "id": "dst_00000003", "label": "GREEN", "last_run": last_run("2026-12-20T00:00:01Z", "GREEN's message.") },
            { "id": "dst_00000004", "label": "RED", "last_run": last_run("2026-12-20T00:00:00Z", "RED's message.") },
            { "id": "dst_00000005", "label": "BLUE", "last_run": last_run("2026-12-19T23:59:59Z", "An old run.") }
        ]);
        *fake.status_after_run.borrow_mut() = Some(after);
        changes(
            &fake,
            "j_dst_00000003",
            &[
                ("dst_00000003", &["staging"]),
                ("dst_00000004", &["staging"]),
            ],
        );
        let (code, out, _) = run_with(&fake, None);
        assert_eq!(code, 1, "{out}");
        assert_eq!(
            out,
            "GREEN: Getting ready\nRED: Getting ready\nGREEN: GREEN's message.\n\
             RED: RED's message.\n"
        );
    }

    /// Ctrl+C asks the core to cancel the job, once; a job that keeps its backup anyway (its
    /// second pass cancelled) ends ok, no further destination starts, and the exit is 1, with
    /// one destination too.
    #[test] // spec: OPS-078
    fn ctrl_c_cancels_the_job_and_stops_before_the_next_destination() {
        let fake = Fake::with(
            &[("dst_00000001", "BLUE"), ("dst_00000002", "RED")],
            vec![
                backed_up("dst_00000001", "ok", 7, 0),
                backed_up("dst_00000002", "ok", 1, 0),
            ],
        );
        fake.interrupt_after.set(Some(3));
        let (code, out, _) = run_with(&fake, None);
        assert_eq!(code, 1, "{out}");
        assert_eq!(fake.cancels(), 1);
        assert!(out.ends_with("Backed up to BLUE: 7 B added.\n"), "{out}");
        assert_eq!(fake.started(), ["dst_00000001"]);

        let fake = Fake::with(
            &[("dst_00000001", "BLUE")],
            vec![backed_up("dst_00000001", "ok", 7, 0)],
        );
        fake.interrupt_after.set(Some(3));
        let (code, out, _) = run_with(&fake, None);
        assert_eq!((code, fake.cancels()), (1, 1), "{out}");
    }

    #[test] // spec: OPS-078
    fn exit_codes_follow_the_outcomes() {
        use Part::*;
        assert_eq!(exit_code(&[Ok, Ok], 2), 0);
        assert_eq!(exit_code(&[Ok, Partial], 2), 3);
        assert_eq!(exit_code(&[Partial, Failed], 2), 1);
        assert_eq!(exit_code(&[Cancelled], 2), 1);
        assert_eq!(exit_code(&[Ok], 2), 1, "a destination left out");
    }

    // -----------------------------------------------------------------------------------------
    // list
    // -----------------------------------------------------------------------------------------

    /// 2026-12-19T12:00:00Z.
    const NOW: i64 = 1_797_681_600;

    fn times(offset: impl Fn(i64) -> i64 + 'static) -> Times<'static> {
        Times {
            now: NOW,
            offset: Box::new(offset),
        }
    }

    /// A destination LILITH is still checking prints the panel's one line for it, and nothing
    /// of its backups.
    #[test] // spec: OPS-050, OPS-084
    fn status_marks_a_destination_being_checked() {
        let answer = json!({
            "line": "No backups yet: your work exists only on this disk",
            "destinations": [
                {"label": "Blue", "checking": true, "seen": false, "last_ok": null},
                {"label": "Red", "checking": false, "seen": true, "last_ok": null},
            ],
        });
        assert_eq!(
            status_lines(&answer, &times(|_| 0)),
            [
                "No backups yet: your work exists only on this disk",
                "Blue: LILITH is checking this drive's backups.",
                "Red: No backups yet; connected",
            ]
        );
    }

    #[test] // spec: OPS-078
    fn list_prints_every_page_in_its_line_format() {
        let fake = Fake::default();
        fake.pages.borrow_mut().insert(
            String::new(),
            ok(json!({ "destination": "dst_00000001", "backups": [
                { "id": "aaaaaaaa11112222", "time": "2026-12-19T09:05:00Z",
                  "workspace": "0123456789abcdef", "tags": [], "files": 1, "bytes": 1 },
                { "id": "bbbbbbbb33334444", "time": "2025-12-31T23:30:00Z",
                  "workspace": "0123456789abcdef", "tags": [], "files": 1, "bytes": 1 }
            ], "next_cursor": "c2" })),
        );
        fake.pages.borrow_mut().insert(
            "c2".into(),
            ok(json!({ "destination": "dst_00000001", "backups": [
                { "id": "cccccccc", "time": "2025-06-01T00:00:00Z", "workspace": null,
                  "tags": [], "files": null, "bytes": null }
            ] })),
        );
        // One hour east of UTC: the second backup is on New Year's Day, this year.
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code =
            list_backups(&fake, "dst_00000001", &times(|_| 3_600), &mut out, &mut err).unwrap();
        assert_eq!(code, 0);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "aaaaaaaa  Backup of 19 December, 10:05  0123456789abcdef\n\
             bbbbbbbb  Backup of 1 January, 00:30  0123456789abcdef\n\
             cccccccc  Backup of 1 June 2025, 01:00\n"
        );

        let fake = Fake::default();
        fake.pages.borrow_mut().insert(
            String::new(),
            error(
                &codes::BACKUP_DESTINATION_MISSING,
                "The backup drive BLUE isn't connected. Connect it, then back up again.",
            ),
        );
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code =
            list_backups(&fake, "dst_00000001", &times(|_| 3_600), &mut out, &mut err).unwrap();
        assert_eq!(code, 1);
        assert!(out.is_empty());
        assert_eq!(
            String::from_utf8(err).unwrap(),
            "The backup drive BLUE isn't connected. Connect it, then back up again.\n"
        );
    }

    // -----------------------------------------------------------------------------------------
    // Words
    // -----------------------------------------------------------------------------------------

    #[test] // spec: OPS-084
    fn sizes_read_as_the_panels_show_them() {
        for (bytes, shown) in [
            (0, "0 B"),
            (1_000, "1,000 B"),
            (1_023, "1,023 B"),
            (1_024, "1 KiB"),
            (1_536, "1.5 KiB"),
            (1 << 20, "1 MiB"),
            ((1 << 20) - 1, "1,024 KiB"),
            (3 << 29, "1.5 GiB"),
            (1_250 << 30, "1,250 GiB"),
        ] {
            assert_eq!(size_text(bytes), shown, "{bytes}");
        }
    }

    #[test] // spec: OPS-084
    fn when_is_in_whole_units_rounded_down() {
        for (secs, shown) in [
            (-5, "just now"),
            (59, "just now"),
            (60, "1 minute ago"),
            (3_599, "59 minutes ago"),
            (3_600, "1 hour ago"),
            (7_200, "2 hours ago"),
            (86_400, "1 day ago"),
            (9 * 86_400 + 5, "9 days ago"),
        ] {
            assert_eq!(when(secs), shown, "{secs}");
        }
    }

    #[test] // spec: OPS-084
    fn utc_times_parse_and_dates_come_back() {
        assert_eq!(parse_utc("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_utc("2028-02-29T12:00:00Z"), Some(1_835_438_400));
        assert_eq!(parse_utc("1999-12-31T23:59:59Z"), Some(946_684_799));
        assert_eq!(parse_utc("2026-12-19T12:00:00Z"), Some(NOW));
        for bad in [
            "",
            "2026-12-19",
            "2026-12-19T12:00:00",
            "2026-12-19T12:00:00+01:00",
            "2026-13-19T12:00:00Z",
            "2026-12-19T12:00:00.5Z",
            "2026-1a-19T12:00:00Z",
        ] {
            assert_eq!(parse_utc(bad), None, "{bad}");
        }
        for days in [-1, 0, 59, 10_956, 21_243, 47_540] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days, "{days}");
        }
        assert_eq!(civil_from_days(21_243), (2028, 2, 29));
    }

    #[test] // spec: OPS-084
    fn a_backups_name_is_local_with_the_year_when_not_this_one() {
        let at = parse_utc("2026-12-12T14:03:59Z").unwrap();
        assert_eq!(
            backup_name(at, &times(|_| 0)),
            "Backup of 12 December, 14:03"
        );
        let at = parse_utc("2025-03-02T08:00:00Z").unwrap();
        assert_eq!(
            backup_name(at, &times(|_| 0)),
            "Backup of 2 March 2025, 08:00"
        );
        // West of UTC: the evening before, in local time.
        let at = parse_utc("2026-07-01T02:30:00Z").unwrap();
        assert_eq!(
            backup_name(at, &times(|_| -5 * 3_600)),
            "Backup of 30 June, 21:30"
        );
    }

    // -----------------------------------------------------------------------------------------
    // reconnect, against a scripted core and console
    // -----------------------------------------------------------------------------------------

    struct FakeReconnect {
        backups: bool,
        found: Outcome<BackupReconnectableResult>,
        answer: Outcome<BackupReconnectResult>,
        /// `(volume_guid, repo_id, password)` of each `backup/reconnect`.
        asked: RefCell<Vec<(String, String, String)>>,
    }

    impl Reconnect for FakeReconnect {
        fn shares_backups(&self) -> bool {
            self.backups
        }

        fn reconnectable(&self) -> Result<Outcome<BackupReconnectableResult>, String> {
            Ok(self.found.clone())
        }

        fn reconnect(
            &self,
            volume_guid: &str,
            repo_id: &str,
            password: &str,
        ) -> Result<Outcome<BackupReconnectResult>, String> {
            self.asked.borrow_mut().push((
                volume_guid.to_string(),
                repo_id.to_string(),
                password.to_string(),
            ));
            Ok(self.answer.clone())
        }
    }

    /// Typed answers, in turn; `prompts` records each prompt with whether it echoed.
    struct Typed {
        answers: VecDeque<&'static str>,
        prompts: Vec<(String, bool)>,
    }

    impl Console for Typed {
        fn line(&mut self, prompt: &str) -> Option<String> {
            self.prompts.push((prompt.to_string(), true));
            self.answers.pop_front().map(str::to_string)
        }

        fn secret(&mut self, prompt: &str) -> Option<Zeroizing<String>> {
            self.prompts.push((prompt.to_string(), false));
            self.answers
                .pop_front()
                .map(|a| Zeroizing::new(a.to_string()))
        }
    }

    fn drive(n: u8, label: &str) -> ReconnectableDrive {
        ReconnectableDrive {
            volume_guid: format!("{{aaaaaaaa-0000-0000-0000-00000000000{n}}}"),
            repo_id: format!("repo{n}"),
            label: label.to_string(),
            root: format!("{}:\\", char::from(b'D' + n)),
            made: "2026-12-01T23:30:00Z".to_string(),
        }
    }

    fn reconnect_run(
        core: &FakeReconnect,
        answers: &[&'static str],
    ) -> (i32, String, String, Vec<(String, bool)>) {
        let mut console = Typed {
            answers: answers.iter().copied().collect(),
            prompts: Vec::new(),
        };
        // UTC+1: the drive made late on 1 December UTC was made on 2 December here.
        let times = Times {
            now: 1_800_000_000,
            offset: Box::new(|_| 3_600),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = reconnect_with(core, &mut console, &times, &mut out, &mut err);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
            console.prompts,
        )
    }

    fn fake(
        drives: Vec<ReconnectableDrive>,
        answer: Outcome<BackupReconnectResult>,
    ) -> FakeReconnect {
        FakeReconnect {
            backups: true,
            found: Outcome::Ok(BackupReconnectableResult { drives }),
            answer,
            asked: RefCell::new(Vec::new()),
        }
    }

    fn reconnected(label: &str) -> Outcome<BackupReconnectResult> {
        Outcome::Ok(BackupReconnectResult {
            destination: "dst_0123abcd".into(),
            label: label.into(),
            added: true,
        })
    }

    /// Two drives listed in Appendix L's words, the second picked after a wrong pick, the
    /// password asked with no echo and handed over as typed.
    #[test] // spec: OPS-103, OPS-050
    fn reconnect_lists_the_drives_asks_which_then_the_password() {
        let core = fake(vec![drive(1, "BLUE"), drive(2, "RED")], reconnected("RED"));
        let (code, out, err, prompts) = reconnect_run(&core, &["3", "two", "2", "abcd efgh"]);
        assert_eq!(code, 0, "{err}");
        assert_eq!(
            out,
            "Backups found on:\n\
             1) BLUE (E:\\), made 2 December 2026\n\
             2) RED (F:\\), made 2 December 2026\n\
             Reconnected RED as a backup drive.\n"
        );
        assert!(err.is_empty(), "{err}");
        let which = ("Which drive? ".to_string(), true);
        let password = (
            "Type the password from your recovery sheet (it isn't shown): ".to_string(),
            false,
        );
        assert_eq!(prompts, [which.clone(), which.clone(), which, password]);
        assert_eq!(
            *core.asked.borrow(),
            [(
                "{aaaaaaaa-0000-0000-0000-000000000002}".to_string(),
                "repo2".to_string(),
                "abcd efgh".to_string()
            )]
        );
        assert!(!out.contains("abcd") && !err.contains("abcd"));
    }

    /// One drive: no "Which drive?".
    #[test] // spec: OPS-103
    fn one_drive_is_not_asked_for() {
        let core = fake(vec![drive(1, "BLUE")], reconnected("BLUE"));
        let (code, _, _, prompts) = reconnect_run(&core, &["PASSWORD"]);
        assert_eq!(code, 0);
        assert_eq!(prompts.len(), 1);
        assert!(!prompts[0].1, "the password isn't shown");
    }

    fn refusal_of(spec: &CodeSpec, message: &str) -> Outcome<BackupReconnectResult> {
        Outcome::Error {
            error: ErrorBody::new(spec, message, "t-1"),
        }
    }

    /// The core's refusals: its words on stderr, exit 1 (2 for `caller.not_allowed`), and after
    /// `backup.password_differs` the way out.
    #[test] // spec: OPS-103, OPS-050
    fn reconnect_refusals_go_to_stderr() {
        let wrong = "That password doesn't open these backups. Nothing was changed.";
        let core = fake(
            vec![drive(1, "BLUE")],
            refusal_of(&codes::BACKUP_WRONG_PASSWORD, wrong),
        );
        let (code, _, err, _) = reconnect_run(&core, &["X"]);
        assert_eq!((code, err.as_str()), (1, format!("{wrong}\n").as_str()));

        let differs = "These backups use another password than LILITH's other backups on this \
                       PC, and LILITH keeps one password for all of them. Nothing was changed.";
        let core = fake(
            vec![drive(1, "BLUE")],
            refusal_of(&codes::BACKUP_PASSWORD_DIFFERS, differs),
        );
        let (code, _, err, _) = reconnect_run(&core, &["X"]);
        assert_eq!(code, 1);
        assert_eq!(err, format!("{differs}\n{RECONNECT_REMOVE_OTHERS}\n"));

        let core = fake(
            vec![drive(1, "BLUE")],
            refusal_of(&codes::CALLER_NOT_ALLOWED, RECONNECT_NEEDS_TERMINAL),
        );
        let (code, _, err, _) = reconnect_run(&core, &["X"]);
        assert_eq!(
            (code, err.as_str()),
            (2, format!("{RECONNECT_NEEDS_TERMINAL}\n").as_str())
        );
    }

    /// Nothing to reconnect: Appendix L's words, exit 1, nothing asked.
    #[test] // spec: OPS-103
    fn no_backups_found_exits_1() {
        let core = fake(Vec::new(), reconnected("X"));
        let (code, out, err, prompts) = reconnect_run(&core, &[]);
        assert_eq!(code, 1);
        assert!(out.is_empty());
        assert_eq!(err, format!("{RECONNECT_NONE_FOUND}\n"));
        assert!(prompts.is_empty());
    }

    /// A core without `backups.v1`: Appendix L's words, exit 2, nothing asked of it or of you.
    #[test] // spec: OPS-103, ARCH-029
    fn a_core_without_backups_v1_is_too_old() {
        let mut core = fake(vec![drive(1, "BLUE")], reconnected("BLUE"));
        core.backups = false;
        let (code, out, err, prompts) = reconnect_run(&core, &["X"]);
        assert_eq!(code, 2);
        assert!(out.is_empty());
        assert_eq!(
            err,
            "This LILITH core is too old for lil backup reconnect. Update LILITH, then try again.\n"
        );
        assert!(prompts.is_empty());
        assert!(core.asked.borrow().is_empty());
    }
}
