//! `lil backup` (OPS-078; Appendix L "`lil backup`"). This version has restic's own command
//! only: `lil backup password-command <destination id>`.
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

use std::io::{IsTerminal as _, Write};

use lil_client::blocking::BlockingClient;
use lil_client::{ClientConfig, StartPolicy};
use lil_platform::Env;
use lil_protocol::backup::BACKUPS_CAPABILITY;
use lil_protocol::codes::CALLER_NOT_ALLOWED;
use lil_protocol::{CallerKind, Outcome};
use zeroize::Zeroizing;

use super::{EXIT_CANNOT_RUN, EXIT_ERROR_RESULT, EXIT_OK, GlobalArgs};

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

#[cfg(test)]
mod tests {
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
}
