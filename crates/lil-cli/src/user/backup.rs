//! `lil backup` (OPS-078; Appendix L "`lil backup`"): `status`, `run` and `list` for people, and
//! restic's own `password-command`. `status` and `list` take the global flags as `lil call`
//! does (they start a core unless `--no-start`, and with `--no-start` and none running they do
//! nothing and exit 0); `run` never starts one.
//!
//! **`status [--json]`** prints `backup.status`'s line, then one line per destination,
//! `<label>: <Last backup: <backup's name> (<when>), or No backups yet>; <connected or not
//! connected>`; `--json` prints the `backup.status` answer. Exit 0.
//!
//! **`run [--destination <id>]`** needs a running core and starts none: with none it says so
//! on stderr and exits 2. It reads the destinations from `backup.status` (`suite.toml`'s
//! order) and backs up to each in turn, or to the one named, with one `backup.run` job each, so
//! every line names its destination: `<label>: <phase>` at each phase of the job (its `phase`
//! on `job:<id>`; "Getting ready" while it runs with none yet), then "Backed up to <label>:
//! <size> added.", "Partial backup to <label>: <n> files could not be read:" and the files
//! (`backup.status`'s `files_unread`, the only paths it prints), or "<label>: <the error's
//! message>". Ctrl+C asks the core to cancel the job that runs (`job.cancel`), and a second
//! Ctrl+C ends `lil` at once. After a cancel, whether the job ended cancelled or kept the backup
//! of its first pass, no further destination is started. Exit 0 when every destination's
//! outcome is `ok`, 3 when one is partial and none failed, else 1 (a destination left out after
//! a cancel counts as not backed up). With no destination, or an id that isn't one, the core's
//! refusal goes to stderr: exit 1.
//!
//! **`list <destination id>`** prints one line per backup, newest first, following every page:
//! `<short id>  Backup of <date>, <time>  <workspace id>`. A refusal (an unknown id, the drive
//! not connected, the password) goes to stderr: exit 1.
//!
//! A backup's name is in local time, "Backup of 12 December, 14:03", with the year after the
//! month when it isn't this year; `<when>` and sizes are as the Backups panel shows them.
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
use lil_protocol::backup::BACKUPS_CAPABILITY;
use lil_protocol::codes::CALLER_NOT_ALLOWED;
use lil_protocol::{CallerKind, EventKind, Outcome, ToolOutput};
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use super::{
    EXIT_CANNOT_RUN, EXIT_ERROR_RESULT, EXIT_OK, Exit, GlobalArgs, UnknownCwdWorkspace, cannot_run,
    connect,
};

/// `lil backup run`: a destination's backup is partial and none failed.
pub const EXIT_PARTIAL: i32 = 3;

/// `lil backup run` with no core running (Appendix L).
pub const NO_CORE: &str =
    "No LILITH core is running, and lil backup run starts none. Open LILITH, then run it again.";

/// How long `run` waits for the job's next event before it looks at Ctrl+C again.
const TICK: Duration = Duration::from_millis(200);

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

/// What `status`, `run` and `list` ask of the core: [`Live`] over the pipe, a fake in the
/// tests.
pub(crate) trait Core {
    /// Calls `tool` with `args` (a JSON object), under a new idempotency key.
    fn call(&self, tool: &str, args: Value) -> Result<Outcome<ToolOutput>, Exit>;
    /// Follows `job:<job_id>` from its first event.
    fn watch(&self, job_id: &str) -> Result<Box<dyn Watch + '_>, Exit>;
}

/// The events of one job's topic.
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

/// The message of an outcome that isn't `ok`.
fn refusal(outcome: &Outcome<ToolOutput>) -> String {
    match outcome {
        Outcome::Error { error } => error.message.clone(),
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
    let targets: Vec<(String, String)> = answer["destinations"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|d| (text(&d["id"]).to_string(), text(&d["label"]).to_string()))
        .filter(|(id, _)| destination.is_none_or(|named| named == id))
        .collect();
    if targets.is_empty() {
        // No destination, or none with the id named: the core's own refusal says which.
        let mut args = json!({});
        if let Some(named) = destination {
            args["destination"] = json!(named);
        }
        let started = core.call("backup.run", args)?;
        let Some(job_id) = job_of(&started) else {
            say(err, &refusal(&started));
            return Ok(EXIT_ERROR_RESULT);
        };
        // A destination added since the status was read: its run is out, and is followed.
        let id = destination.unwrap_or_default();
        let part = follow(core, &job_id, id, id, interrupted, out)?;
        return Ok(exit_code(&[part], 1));
    }
    let mut parts = Vec::new();
    for (id, label) in &targets {
        if interrupted() || parts.last() == Some(&Part::Cancelled) {
            break;
        }
        let started = core.call("backup.run", json!({ "destination": id }))?;
        let part = match job_of(&started) {
            Some(job_id) => follow(core, &job_id, id, label, interrupted, out)?,
            None => {
                say(out, &format!("{label}: {}", refusal(&started)));
                Part::Failed
            }
        };
        parts.push(part);
    }
    Ok(exit_code(&parts, targets.len()))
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

/// Follows the job of `destination` to its end, printing its phases and then its outcome.
fn follow(
    core: &dyn Core,
    job_id: &str,
    destination: &str,
    label: &str,
    interrupted: &dyn Fn() -> bool,
    out: &mut dyn Write,
) -> Result<Part, Exit> {
    let mut cancel_asked = false;
    let mut cancel_on_ctrl_c = |core: &dyn Core| -> Result<(), Exit> {
        if !cancel_asked && interrupted() {
            cancel_asked = true;
            // It ends cancelled, or, past its first pass, keeps that pass's backup.
            core.call("job.cancel", json!({ "job_id": job_id }))?;
        }
        Ok(())
    };
    {
        let mut shown: Option<&str> = None;
        let mut watch = core.watch(job_id)?;
        loop {
            cancel_on_ctrl_c(core)?;
            match watch.next(TICK) {
                Heard::Event(data) => {
                    let Some(job) = summary_of(&data) else {
                        continue;
                    };
                    if let Some(word) = phase_word(job)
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
    ended(core, &job, destination, label, out)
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
        Some("staging") => Some("Getting ready"),
        Some("backup") => Some("Backing up files"),
        Some("second pass") => Some("Catching files that changed"),
        Some("retention") => Some("Removing old backups"),
        Some("check") => Some("Checking the backups"),
        Some(_) => None,
        None if job["status"] == "running" => Some("Getting ready"),
        None => None,
    }
}

/// Prints how the finished `job` ended for `destination`.
fn ended(
    core: &dyn Core,
    job: &Value,
    destination: &str,
    label: &str,
    out: &mut dyn Write,
) -> Result<Part, Exit> {
    let error = text(&job["error"]["message"]);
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
            say(out, &format!("{label}: {message}"));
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

/// `<short id>  Backup of <date>, <time>  <workspace id>`.
fn list_line(row: &Value, times: &Times<'_>) -> String {
    let id = text(&row["id"]);
    let short = id.get(..8).unwrap_or(id);
    let time = text(&row["time"]);
    let name =
        parse_utc(time).map_or_else(|| format!("Backup of {time}"), |at| backup_name(at, times));
    match row["workspace"].as_str() {
        Some(ws) => format!("{short}  {name}  {ws}"),
        None => format!("{short}  {name}"),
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
    // A scripted core: the outcomes a test core can't reach, since it sees no drive (OPS-090).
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
                "backup.run" => {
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
                    ok(json!({ "job": { "job_id": id, "status": "queued" } }))
                }
                "job.wait" => {
                    let id = text(&args["job_id"]);
                    ok(json!({ "job": self.ended.borrow()[id].clone(), "done": true }))
                }
                "job.cancel" => ok(json!({})),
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
    // run
    // -----------------------------------------------------------------------------------------

    /// Every destination in `suite.toml`'s order, each with its phases and its size: exit 0.
    #[test] // spec: OPS-078
    fn run_backs_up_to_every_destination_in_order() {
        let fake = Fake::with(
            &[("dst_00000001", "BLUE"), ("dst_00000002", "RED")],
            vec![
                backed_up("dst_00000001", "ok", 3 << 29, 0),
                backed_up("dst_00000002", "ok", 2048, 0),
            ],
        );
        let (code, out, err) = run_with(&fake, None);
        assert_eq!(code, 0, "{out}{err}");
        assert_eq!(
            out,
            "BLUE: Getting ready\nBLUE: Backing up files\nBLUE: Catching files that changed\n\
             BLUE: Removing old backups\nBacked up to BLUE: 1.5 GiB added.\n\
             RED: Getting ready\nRED: Backing up files\nRED: Catching files that changed\n\
             RED: Removing old backups\nBacked up to RED: 2 KiB added.\n"
        );
        assert!(err.is_empty(), "{err}");
        assert_eq!(fake.started(), ["dst_00000001", "dst_00000002"]);
    }

    /// The one named, and no other.
    #[test] // spec: OPS-078
    fn run_with_a_destination_backs_up_to_that_one() {
        let fake = Fake::with(
            &[("dst_00000001", "BLUE"), ("dst_00000002", "RED")],
            vec![backed_up("dst_00000002", "ok", 10, 0)],
        );
        let (code, out, _) = run_with(&fake, Some("dst_00000002"));
        assert_eq!(code, 0, "{out}");
        assert!(out.ends_with("Backed up to RED: 10 B added.\n"), "{out}");
        assert!(!out.contains("BLUE"), "{out}");
        assert_eq!(fake.started(), ["dst_00000002"]);
    }

    /// A partial backup lists its files: exit 3, unless another destination failed (1).
    #[test] // spec: OPS-076, OPS-078
    fn a_partial_backup_lists_its_files_and_exits_3() {
        let fake = Fake::with(
            &[("dst_00000001", "BLUE"), ("dst_00000002", "RED")],
            vec![
                backed_up("dst_00000001", "partial", 5, 2),
                backed_up("dst_00000002", "ok", 5, 0),
            ],
        );
        fake.status.borrow_mut()["destinations"][0]["last_run"] = json!({
            "outcome": "partial", "partial_count": 2,
            "files_unread": ["<workspace>/a.png", "<workspace>/Ünïcödé space.txt"]
        });
        let (code, out, _) = run_with(&fake, None);
        assert_eq!(code, 3, "{out}");
        assert!(
            out.contains(
                "Partial backup to BLUE: 2 files could not be read:\n<workspace>/a.png\n\
                 <workspace>/Ünïcödé space.txt\n"
            ),
            "{out}"
        );
        assert!(out.ends_with("Backed up to RED: 5 B added.\n"), "{out}");

        let fake = Fake::with(
            &[("dst_00000001", "BLUE"), ("dst_00000002", "RED")],
            vec![
                backed_up("dst_00000001", "partial", 5, 1),
                unfinished(
                    "dst_00000002",
                    "failed",
                    "The backup drive RED isn't connected. Connect it, then back up again.",
                ),
            ],
        );
        let (code, out, _) = run_with(&fake, None);
        assert_eq!(code, 1, "{out}");
        assert!(
            out.contains("Partial backup to BLUE: 1 file could not be read:\n"),
            "{out}"
        );
        assert!(
            out.ends_with(
                "RED: The backup drive RED isn't connected. Connect it, then back up again.\n"
            ),
            "{out}"
        );
    }

    /// A failed destination says why and the run goes on to the next: exit 1.
    #[test] // spec: OPS-078
    fn a_failed_destination_says_why_and_the_next_still_runs() {
        let fake = Fake::with(
            &[("dst_00000001", "BLUE"), ("dst_00000002", "RED")],
            vec![
                unfinished("dst_00000001", "failed", "BLUE's message."),
                backed_up("dst_00000002", "ok", 1, 0),
            ],
        );
        let (code, out, _) = run_with(&fake, None);
        assert_eq!(code, 1, "{out}");
        assert!(
            out.starts_with("BLUE: Getting ready\nBLUE: BLUE's message.\n"),
            "{out}"
        );
        assert!(out.ends_with("Backed up to RED: 1 B added.\n"), "{out}");
        assert_eq!(fake.started(), ["dst_00000001", "dst_00000002"]);

        // Refused with no job (another run is out): the same kind of line.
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

    /// Ctrl+C asks the core to cancel the job, once; a job that keeps its backup anyway (its
    /// second pass cancelled) ends ok, and no further destination starts.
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
    }

    /// No destination, or an id that isn't one: the core's refusal on stderr, exit 1.
    #[test] // spec: OPS-078
    fn with_no_destination_the_cores_refusal_says_so() {
        let fake = Fake::with(&[], Vec::new());
        fake.refuse.borrow_mut().push((
            String::new(),
            error(
                &codes::BACKUP_NO_DESTINATION,
                "There is no backup drive yet. Add one in the Backups panel.",
            ),
        ));
        let (code, out, err) = run_with(&fake, None);
        assert_eq!(code, 1);
        assert!(out.is_empty(), "{out}");
        assert_eq!(
            err,
            "There is no backup drive yet. Add one in the Backups panel.\n"
        );

        let fake = Fake::with(&[("dst_00000001", "BLUE")], Vec::new());
        fake.refuse.borrow_mut().push((
            "dst_0000000f".into(),
            error(
                &codes::PARAMS_INVALID,
                "destination: no backup destination has this id.",
            ),
        ));
        let (code, out, err) = run_with(&fake, Some("dst_0000000f"));
        assert_eq!(code, 1);
        assert!(out.is_empty(), "{out}");
        assert_eq!(err, "destination: no backup destination has this id.\n");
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
    // status and list
    // -----------------------------------------------------------------------------------------

    /// 2026-12-19T12:00:00Z.
    const NOW: i64 = 1_797_681_600;

    fn times(offset: impl Fn(i64) -> i64 + 'static) -> Times<'static> {
        Times {
            now: NOW,
            offset: Box::new(offset),
        }
    }

    #[test] // spec: OPS-078, APP-134
    fn status_prints_the_line_then_each_destination() {
        let fake = Fake::default();
        *fake.status.borrow_mut() = json!({
            "state": "ok", "line": "Backed up 2 hours ago",
            "destinations": [
                { "id": "dst_00000001", "label": "BLUE", "seen": true,
                  "last_ok": "2026-12-19T10:00:00Z" },
                { "id": "dst_00000002", "label": "Ünïcödé space", "seen": false,
                  "last_ok": null }
            ],
            "running": null
        });
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = show_status(&fake, false, &times(|_| 0), &mut out, &mut err).unwrap();
        assert_eq!(code, 0);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "Backed up 2 hours ago\n\
             BLUE: Last backup: Backup of 19 December, 10:00 (2 hours ago); connected\n\
             Ünïcödé space: No backups yet; not connected\n"
        );

        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = show_status(&fake, true, &times(|_| 0), &mut out, &mut err).unwrap();
        assert_eq!(code, 0);
        let printed: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(printed, *fake.status.borrow());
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
}
