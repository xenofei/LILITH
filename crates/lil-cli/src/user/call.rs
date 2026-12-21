//! `lil call <tool> [<JSON object> | -] [--idempotency-key <k>]` (ARCH-016): prints the
//! `Outcome` as pretty JSON. Exit 0 for `ok`, 1 for `error`, 4 for `pending_confirmation`.
//! Without a key, `lil-client` mints one, so the call runs once. An `app/*` name is sent as
//! that method, so the core answers it as it answers a `cli` caller (`caller.not_allowed` for
//! an app's own method); it takes no key, so `--idempotency-key` with one is a usage error.
//!
//! **A recovery sheet** (Appendix L "The recovery sheet"). An `ok` of `backup.destination_add`
//! that holds `recovery_sheet` is printed after [`sheet_counts_once`] (on stderr, so stdout
//! stays the answer alone), stdout flushed, and only then acknowledged with
//! `backup/sheet_shown` on the same connection: the add stands only once the core hears it,
//! and `lil` then says [`added`]. When the core refuses the acknowledgement, the add is undone:
//! `lil` says so on stderr ([`sheet_lost`], then [`THROW_AWAY`]) and exits 1. When it can't
//! tell (the connection closed or timed out: the core may have heard it), it asks on a new
//! connection whether the add stood (`backup/add_state`, every 2 s for at most 2 minutes; a
//! draining core counts as a lost connection, so the next core is asked): stood, [`added`];
//! undone, the same lines as a refusal; no answer either way, [`unconfirmed`] and exit 1, never
//! that the drive wasn't added. While it waits, a reason the core gives is printed once
//! ([`plug_back_in`], [`cant_read_yet`]). On a test channel, `LIL_TEST_SETTLE_SECS` shortens
//! the 2 minutes ([`settle_within`]).

use std::io::Read as _;

use std::time::{Duration, Instant};

use lil_client::blocking::BlockingClient;
use lil_client::{ClientError, StartPolicy, resolve_workspace};
use lil_platform::{Channel, ENV_TEST_SETTLE_SECS, Env};
use lil_protocol::Outcome;
use lil_protocol::backup::{AddState, AddStateReason, BackupAddStateResult};
use serde_json::{Map, Value};

use super::{
    EXIT_ERROR_RESULT, EXIT_OK, EXIT_PENDING, Exit, GlobalArgs, UnknownCwdWorkspace, cannot_run,
    config, connect, print_line,
};

pub(super) fn run(
    global: &GlobalArgs,
    tool: &str,
    args: Option<&str>,
    key: Option<String>,
) -> Result<i32, Exit> {
    // Checked before any core is involved: a usage error never starts one.
    let args = arguments(args)?;
    if tool == "workspace.doctor" && args.contains_key("offers") {
        // An offer runs only after the person's own `y` (owner question 1).
        return Err(cannot_run(
            "workspace.doctor's offers run only through lil doctor, which asks first; run lil \
             doctor in a terminal.",
        ));
    }
    let app_method = tool.starts_with(lil_protocol::method::APP_PREFIX);
    if app_method && key.is_some() {
        // Never dropped silently (CA-walk review M-6).
        return Err(cannot_run(format!(
            "{tool} takes no idempotency key: an app/* call is sent as that method, which has \
             none. Leave out --idempotency-key."
        )));
    }
    let Some(client) = connect(global, UnknownCwdWorkspace::Fail)? else {
        return Ok(EXIT_OK);
    };
    // An `app/*` name is that method, which the core answers for this caller (Checkpoint A
    // walkthrough, ODD-2): never a tool it doesn't know.
    if app_method {
        let outcome = client
            .app_call(tool, Value::Object(args))
            .map_err(cannot_run)?;
        return print_outcome(&outcome).map(|(code, _)| code);
    }
    let outcome = client.call_tool(tool, args, key).map_err(cannot_run)?;
    let sheet = sheet_shown(tool, &outcome);
    if let Some((_, label)) = &sheet {
        eprintln!("{}", sheet_counts_once(label));
    }
    let (code, printed) = print_outcome(&outcome)?;
    let Some((destination, label)) = sheet else {
        return Ok(code);
    };
    // Printed and flushed ([`print_line`]): the sheet is on the terminal now. Not printed, it
    // isn't acknowledged, and the add is undone.
    if !printed {
        eprintln!("{}", sheet_lost(&label));
        eprintln!("{THROW_AWAY}");
        return Ok(EXIT_ERROR_RESULT);
    }
    match client.backup_sheet_shown(&destination) {
        Ok(Outcome::Ok(_)) => {
            eprintln!("{}", added(&label));
            Ok(code)
        }
        // The core refused it: the add is undone, or will be.
        Ok(_) => {
            eprintln!("{}", sheet_lost(&label));
            eprintln!("{THROW_AWAY}");
            Ok(EXIT_ERROR_RESULT)
        }
        // It may have been heard: the add may stand. Asked on a new connection.
        Err(_) => {
            drop(client);
            match settled(global, &destination, &label) {
                Some(AddState::Stood) => {
                    eprintln!("{}", added(&label));
                    Ok(code)
                }
                Some(_) => {
                    eprintln!("{}", sheet_lost(&label));
                    eprintln!("{THROW_AWAY}");
                    Ok(EXIT_ERROR_RESULT)
                }
                None => {
                    eprintln!("{}", unconfirmed(&label));
                    Ok(EXIT_ERROR_RESULT)
                }
            }
        }
    }
}

/// How long `lil call` asks whether an add stood when its acknowledgement got no answer.
const SETTLE_WITHIN: Duration = Duration::from_secs(120);
/// How often it asks.
const SETTLE_EVERY: Duration = Duration::from_secs(2);

/// [`SETTLE_WITHIN`], or on a test channel the whole seconds `LIL_TEST_SETTLE_SECS` names (a
/// value that isn't a number is ignored).
fn settle_within(channel: &Channel, var: &dyn Fn(&str) -> Option<String>) -> Duration {
    match channel {
        Channel::Test(_) => var(ENV_TEST_SETTLE_SECS)
            .and_then(|v| v.trim().parse().ok())
            .map_or(SETTLE_WITHIN, Duration::from_secs),
        _ => SETTLE_WITHIN,
    }
}

/// What one `backup/add_state` answer tells [`settled`].
#[derive(Debug, PartialEq, Eq)]
enum Read {
    /// Stood or undone.
    Decided(AddState),
    /// Waiting or undoing, with the core's reason, if any.
    Undecided(Option<AddStateReason>),
    /// No answer, or a draining core: asked again on a new connection.
    Reconnect,
    /// Refused: no answer will say it.
    Refused,
}

fn read(answer: Result<Outcome<BackupAddStateResult>, ClientError>) -> Read {
    match answer {
        Ok(Outcome::Ok(read)) => match read.state {
            AddState::Stood | AddState::Undone => Read::Decided(read.state),
            AddState::Waiting | AddState::Undoing => Read::Undecided(read.reason),
        },
        Ok(Outcome::Error { error }) if error.code == lil_protocol::codes::CORE_DRAINING.code => {
            Read::Reconnect
        }
        Ok(_) => Read::Refused,
        Err(_) => Read::Reconnect,
    }
}

/// Whether the add that made `destination` (the drive `label`) stood or was undone
/// (`backup/add_state`, read only: the add is never sent again), asked on a new connection
/// every [`SETTLE_EVERY`] till one of the two, for at most [`settle_within`]; `None` when no
/// answer said either. A reason the core gives is printed once, on stderr. Its connections
/// are made with the configuration [`connect`] used, quietly: a core that is gone, stopping
/// or starting is only asked again, and prints nothing.
fn settled(global: &GlobalArgs, destination: &str, label: &str) -> Option<AddState> {
    let within = Env::from_process().map_or(SETTLE_WITHIN, |env| {
        settle_within(env.channel(), &|name| std::env::var(name).ok())
    });
    let deadline = Instant::now() + within;
    let mut cfg = config(global, StartPolicy::StartIfNeeded).ok()?;
    let cwd = std::env::current_dir().ok()?;
    cfg.set_workspace(resolve_workspace(&cfg.env, global.workspace.as_deref(), &cwd).ok()?);
    let mut client = None;
    let mut said = None;
    loop {
        if client.is_none() {
            client = BlockingClient::connect(&cfg).ok();
        }
        if let Some(c) = &client {
            match read(c.backup_add_state(destination)) {
                Read::Decided(state) => return Some(state),
                Read::Undecided(reason) => {
                    if let Some(why) = reason
                        && reason != said
                    {
                        eprintln!("{}", waiting_because(why, label));
                        said = reason;
                    }
                }
                Read::Reconnect => client = None,
                Read::Refused => return None,
            }
        }
        if Instant::now() + SETTLE_EVERY > deadline {
            return None;
        }
        std::thread::sleep(SETTLE_EVERY);
    }
}

/// The line for why the add of the drive `label` isn't decided yet.
fn waiting_because(reason: AddStateReason, label: &str) -> String {
    match reason {
        AddStateReason::DriveAway => plug_back_in(label),
        AddStateReason::Unreadable => cant_read_yet(label),
    }
}

/// Printed above a recovery sheet: it counts only once LILITH says the drive `label` was added
/// (Appendix L "The recovery sheet").
pub(crate) fn sheet_counts_once(label: &str) -> String {
    format!("This sheet counts only once LILITH says below that {label} was added.")
}

/// Printed once the core heard that the sheet is on screen: the drive `label` stands.
pub(crate) fn added(label: &str) -> String {
    format!("Added {label} as a backup drive.")
}

/// Printed when `lil` can't tell whether the core heard that the sheet is on screen (the
/// connection closed, or no answer came in time).
pub(crate) fn unconfirmed(label: &str) -> String {
    format!(
        "LILITH couldn't confirm that {label} was added. Keep the sheet above until `lil backup \
         status` lists it."
    )
}

/// What `lil` says when the core didn't hear that a printed recovery sheet is on screen, so
/// the drive `label` wasn't added (the panel's words too; Appendix L "The recovery sheet").
pub(crate) fn sheet_lost(label: &str) -> String {
    format!("LILITH didn't hear back in time, so {label} wasn't added. Add it again.")
}

/// The line after [`sheet_lost`]: the printed sheet's password opens nothing.
pub(crate) const THROW_AWAY: &str = "Throw away the sheet above.";

/// Printed while `lil` waits, when the core says the drive `label` isn't connected
/// (`drive_away`; the panel's words too, Appendix L "The recovery sheet").
pub(crate) fn plug_back_in(label: &str) -> String {
    format!(
        "Plug {label} back in so LILITH can tell whether it was added. Keep this sheet until \
         then."
    )
}

/// Printed while `lil` waits, when the core says it can't read the drive `label`
/// (`unreadable`; the panel's words too).
pub(crate) fn cant_read_yet(label: &str) -> String {
    format!(
        "LILITH can't read {label} right now, so it can't tell yet whether it was added. Keep \
         this sheet until it can."
    )
}

/// The destination id and label of an `ok` of `backup.destination_add` that holds a recovery
/// sheet; `None` for any other outcome.
fn sheet_shown(
    tool: &str,
    outcome: &Outcome<lil_protocol::ToolOutput>,
) -> Option<(String, String)> {
    let Outcome::Ok(output) = outcome else {
        return None;
    };
    let s = &output.structured;
    if tool != "backup.destination_add" || !s["recovery_sheet"].is_object() {
        return None;
    }
    let destination = s["destination"]["id"].as_str()?.to_string();
    let label = s["destination"]["label"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    Some((destination, label))
}

/// Prints `outcome` as pretty JSON; its exit code, and whether stdout took it all.
fn print_outcome<T: serde::Serialize>(outcome: &Outcome<T>) -> Result<(i32, bool), Exit> {
    let text = serde_json::to_string_pretty(outcome)
        .map_err(|e| cannot_run(format!("Cannot print the core's answer: {e}")))?;
    let printed = print_line(&text).is_ok();
    let code = match outcome {
        Outcome::Ok(_) => EXIT_OK,
        Outcome::Error { .. } => EXIT_ERROR_RESULT,
        Outcome::PendingConfirmation(_) => EXIT_PENDING,
    };
    Ok((code, printed))
}

/// The tool's arguments: `{}` when none are given, stdin for `-`, else the text itself. It
/// must be a JSON object.
fn arguments(raw: Option<&str>) -> Result<Map<String, Value>, Exit> {
    let text = match raw {
        None => return Ok(Map::new()),
        Some("-") => {
            let mut text = String::new();
            std::io::stdin()
                .read_to_string(&mut text)
                .map_err(|e| cannot_run(format!("Cannot read the arguments from stdin: {e}")))?;
            text
        }
        Some(text) => text.to_string(),
    };
    parse_object(&text).map_err(cannot_run)
}

/// `text` as a JSON object, or a plain message saying why not.
fn parse_object(text: &str) -> Result<Map<String, Value>, String> {
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(other) => Err(format!(
            "The arguments must be a JSON object, like {{\"text\":\"hi\"}}, not {}.",
            kind(&other)
        )),
        Err(e) => Err(format!(
            "The arguments are not valid JSON ({e}); give a JSON object, like {{\"text\":\"hi\"}}."
        )),
    }
}

fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "true or false",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: ARCH-016
    fn arguments_must_be_a_json_object() {
        let map = parse_object("{\"text\":\"Ünïcödé space\"}").unwrap();
        assert_eq!(map["text"], "Ünïcödé space");
        assert!(parse_object(" {} \n").unwrap().is_empty());
        for (text, said) in [
            ("[1]", "a list"),
            ("\"x\"", "a string"),
            ("3", "a number"),
            ("null", "null"),
            ("true", "true or false"),
        ] {
            let err = parse_object(text).unwrap_err();
            assert!(err.contains("JSON object"), "{text}: {err}");
            assert!(err.contains(said), "{text}: {err}");
        }
        for bad in ["", "{", "{text: 1}"] {
            let err = parse_object(bad).unwrap_err();
            assert!(err.contains("not valid JSON"), "{bad}: {err}");
        }
        assert!(arguments(None).unwrap().is_empty());
    }

    /// `LIL_TEST_SETTLE_SECS` counts on test channels only; a value that isn't a number is
    /// ignored.
    #[test] // spec: OPS-050, OPS-090
    fn the_settle_knob_is_read_on_test_channels_only() {
        let set = |v: &'static str| {
            move |name: &str| (name == ENV_TEST_SETTLE_SECS).then(|| v.to_string())
        };
        let test = Channel::Test("ab12cd34".into());
        assert_eq!(settle_within(&test, &set("3")), Duration::from_secs(3));
        assert_eq!(settle_within(&test, &set(" 0 ")), Duration::ZERO);
        assert_eq!(settle_within(&test, &set("soon")), SETTLE_WITHIN);
        assert_eq!(settle_within(&test, &|_| None), SETTLE_WITHIN);
        for other in [Channel::Dev, Channel::Stable] {
            assert_eq!(settle_within(&other, &set("3")), SETTLE_WITHIN);
        }
    }

    /// A draining core is asked again on a new connection, as a lost one is; any other refusal
    /// ends the wait.
    #[test] // spec: OPS-050
    fn a_draining_core_counts_as_a_lost_connection() {
        use lil_protocol::{ErrorBody, codes};
        let refused = |spec: &codes::CodeSpec| Outcome::Error {
            error: ErrorBody::new(spec, "words", "t1"),
        };
        assert_eq!(read(Ok(refused(&codes::CORE_DRAINING))), Read::Reconnect);
        assert_eq!(read(Err(ClientError::NotRunning)), Read::Reconnect);
        assert_eq!(read(Ok(refused(&codes::CALLER_NOT_ALLOWED))), Read::Refused);
        assert_eq!(read(Ok(refused(&codes::PARAMS_INVALID))), Read::Refused);
        let ok = |state, reason| Outcome::Ok(BackupAddStateResult { state, reason });
        assert_eq!(
            read(Ok(ok(AddState::Stood, None))),
            Read::Decided(AddState::Stood)
        );
        assert_eq!(
            read(Ok(ok(AddState::Undone, None))),
            Read::Decided(AddState::Undone)
        );
        assert_eq!(read(Ok(ok(AddState::Waiting, None))), Read::Undecided(None));
        let away = Some(AddStateReason::DriveAway);
        assert_eq!(read(Ok(ok(AddState::Undoing, away))), Read::Undecided(away));
    }
}
