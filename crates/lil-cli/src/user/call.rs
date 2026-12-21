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
//! connection whether the add stood (`backup/add_state`, every 2 s for at most 2 minutes):
//! stood, [`added`]; undone, the same lines as a refusal; no answer either way, [`unconfirmed`]
//! and exit 1, never that the drive wasn't added.

use std::io::Read as _;

use std::time::{Duration, Instant};

use lil_protocol::Outcome;
use lil_protocol::backup::AddState;
use serde_json::{Map, Value};

use super::{
    EXIT_ERROR_RESULT, EXIT_OK, EXIT_PENDING, Exit, GlobalArgs, UnknownCwdWorkspace, cannot_run,
    connect, print_line,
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
            match settled(global, &destination) {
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

/// Whether the add that made `destination` stood or was undone (`backup/add_state`, read
/// only: the add is never sent again), asked on a new connection every [`SETTLE_EVERY`] till
/// one of the two, for at most [`SETTLE_WITHIN`]; `None` when no answer said either.
fn settled(global: &GlobalArgs, destination: &str) -> Option<AddState> {
    let deadline = Instant::now() + SETTLE_WITHIN;
    let mut client = None;
    loop {
        if client.is_none() {
            client = connect(global, UnknownCwdWorkspace::Fail).ok().flatten();
        }
        if let Some(c) = &client {
            match c.backup_add_state(destination) {
                Ok(Outcome::Ok(read)) => match read.state {
                    AddState::Stood | AddState::Undone => return Some(read.state),
                    AddState::Waiting | AddState::Undoing => {}
                },
                // Refused: no answer will say it.
                Ok(_) => return None,
                Err(_) => client = None,
            }
        }
        if Instant::now() + SETTLE_EVERY > deadline {
            return None;
        }
        std::thread::sleep(SETTLE_EVERY);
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
}
