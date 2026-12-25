//! The restic runner (OPS-049, OPS-076, OPS-081; Appendix L "The pinned tool" and "restic's
//! exit codes"): the one place in the suite that starts restic.
//!
//! Every call runs `restic --json --repo <repo> --cache-dir <local>\cache\restic\
//! --password-command "<lil.exe>" "backup" "password-command" "<destination id>" <args>`, with no
//! console window, in a kill-on-close job object that ends it (and the password command it
//! starts) with the core, and with restic's own password and repository variables taken out of
//! its environment, so only the flags speak. The password reaches restic only through
//! `--password-command` (the core's guard answers it, [`super::secret::Operations`]); an
//! access key only as a variable of that one child's environment ([`SecretEnv`]). Neither is
//! ever an argument. Each restic's process id and creation time go to the operation that
//! started it (the [`super::secret::Operation`] every [`Restic`] is made with, so no restic runs
//! outside one) for the guard, and leave it when restic exits.
//!
//! restic's `--json` lines on stdout become [`Message`]s (`status`, `summary`, `error`); its exit
//! code becomes an [`Outcome`]. A failure ([`Outcome::Failed`]) is told by how it ended
//! ([`End`], from its exit code or a stable error form of the pinned restic), which has its
//! own plain line ([`super::run::end_line`]); restic's own text, its last JSON error (an `error`
//! line, or the `exit_error` it writes to stderr), is only its [`Failure::details`], shown
//! collapsed under that line: every path replaced by `<path>` ([`without_paths`]), the PC's
//! and the Windows user's names and the lock holder taken out, and capped ([`details`]). The
//! log names only the subcommand, its exit code and how long it took: never an argument, a path
//! or a message.

use std::ffi::{OsStr, OsString};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;

use super::secret::{Recorder, SecretEnv, Started};

/// The longest one restic call may run before it is killed with its process tree.
pub const RUN_LIMIT: Duration = Duration::from_secs(7 * 24 * 3600);

/// The longest a `snapshots` probe may run: `lil doctor`'s drive check and
/// `backup/reconnectable`'s and `backup/reconnect`'s password checks (Appendix L). Each run of
/// a probe has it, the `unlock` of a stale lock and the retry included, so one probe may take
/// [`lil_protocol::backup::PROBE_CALLS`] times it.
pub const PROBE_LIMIT: Duration = Duration::from_secs(lil_protocol::backup::PROBE_SECS);

/// The variables restic would read instead of the flags: never passed on from the core's own
/// environment.
const REMOVED_VARS: &[&str] = &[
    "RESTIC_PASSWORD",
    "RESTIC_PASSWORD_FILE",
    "RESTIC_PASSWORD_COMMAND",
    "RESTIC_REPOSITORY",
    "RESTIC_REPOSITORY_FILE",
    "RESTIC_CACHE_DIR",
    "RESTIC_KEY_HINT",
];

/// The stand-in for a path in a [`Failure`]'s details.
pub const PATH_MARK: &str = "<path>";

/// The stand-ins for the PC's name and the Windows user's in a [`Failure`]'s details.
pub const PC_MARK: &str = "<pc>";
pub const USER_MARK: &str = "<user>";

/// The most characters of restic's text a [`Failure`]'s details keep; past it, they end in
/// `…`.
pub const DETAILS_MAX: usize = 1000;

/// Where a repository is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoAddr {
    /// A folder: a drive destination's repository folder.
    Folder(PathBuf),
}

impl RepoAddr {
    fn arg(&self) -> &OsStr {
        match self {
            RepoAddr::Folder(path) => path.as_os_str(),
        }
    }

    fn path(&self) -> &Path {
        match self {
            RepoAddr::Folder(path) => path,
        }
    }
}

/// The parts of the password command for `destination`: `lil.exe` and its arguments
/// (Appendix L).
pub fn password_command(lil_exe: &Path, destination: &str) -> Vec<String> {
    vec![
        lil_exe.to_string_lossy().into_owned(),
        "backup".to_string(),
        "password-command".to_string(),
        destination.to_string(),
    ]
}

/// The `--password-command` value: each part in double quotes, as restic splits it (it runs
/// the command itself, with no shell). `None` when a part holds a double quote, which can't be
/// quoted so (no Windows path or destination id does).
fn quoted(parts: &[String]) -> Option<String> {
    if parts.is_empty() || parts.iter().any(|p| p.contains('"')) {
        return None;
    }
    Some(
        parts
            .iter()
            .map(|p| format!("\"{p}\""))
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// How a restic call ended (Appendix L "restic's exit codes").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Exit code 0.
    Ok,
    /// Exit code 3: a backup was saved, but these files couldn't be read (OPS-076).
    Partial(Vec<PathBuf>),
    /// Exit code 10: no repository where it was looked for (`backup.destination_missing`).
    NoRepo,
    /// Exit code 11: a stale lock (OPS-081: the caller unlocks and retries once).
    Locked,
    /// Exit code 12: the password doesn't open the repository (`backup.wrong_password`).
    WrongPassword,
    /// Stopped by its cancellation ([`Restic::cancelled_by`]) at a line it printed, and killed.
    Cancelled,
    /// Any other end (`backup.tool`).
    Failed(Failure),
}

/// A restic call that failed (`backup.tool`): how it ended, and what restic said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub end: End,
    /// restic's own text, path-free and scrubbed ([`details`]), or LILITH's own about a start
    /// that failed; empty when there is none. Only ever the error's `detail`, never its line.
    pub details: String,
}

impl Failure {
    pub fn new(end: End, details: impl Into<String>) -> Failure {
        Failure {
            end,
            details: details.into(),
        }
    }

    /// `outcome` where it can only be a failure: a call that can't be partial ended with exit
    /// code 3, one that wasn't unlocked found a lock, or one was cancelled that nothing here
    /// cancels. `None` for ok, and for the outcomes with their own codes (exit codes 10, 12).
    pub fn of(outcome: Outcome) -> Option<Failure> {
        match outcome {
            Outcome::Ok | Outcome::NoRepo | Outcome::WrongPassword => None,
            Outcome::Failed(failure) => Some(failure),
            Outcome::Locked => Some(Failure::new(End::Locked, "")),
            Outcome::Cancelled => Some(Failure::new(End::Interrupted, "")),
            Outcome::Partial(_) => Some(Failure::new(
                End::Other,
                "restic ended with code 3: some files couldn't be read.",
            )),
        }
    }
}

/// How a failed restic call ended, as LILITH tells it (Appendix L "restic's exit codes"): each
/// has its own plain line ([`super::run::end_line`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// Exit code 1, told by none of the forms below: a fatal error.
    Fatal,
    /// Exit code 130, or a cancel nothing here asked for.
    Interrupted,
    /// Still locked after the one unlock (OPS-081), or locked where nothing unlocks.
    Locked,
    /// Killed for running past its limit ([`RUN_LIMIT`], [`PROBE_LIMIT`]).
    TimedOut,
    /// A disk ran out of space.
    DiskFull,
    /// Windows denied access, or the drive is write-protected.
    Denied,
    /// `check` found damaged data.
    Damaged,
    /// The repository couldn't be opened.
    CantOpen,
    /// restic.exe failed its pin check (OPS-049), so it never ran: its words.
    Exe(&'static str),
    /// LILITH couldn't start it: its password command can't be given, its cache folder can't
    /// be made, or Windows didn't start it.
    NotStarted,
    /// LILITH lost the call: the thread that waited for it stopped.
    Unexpected,
    /// Anything else.
    Other,
}

/// How a call that exited with `code`, saying `text`, ended. The forms are those of restic
/// 0.20.0, the pinned version (`tools/pins/restic.toml`): check them again when the pin moves.
/// Windows' own error texts are as Go's `syscall.Errno` gives them on an English Windows.
fn end_of(code: i32, text: &str) -> End {
    let text = text.to_ascii_lowercase();
    let says = |forms: &[&str]| forms.iter().any(|f| text.contains(f));
    // ERROR_DISK_FULL (112) "There is not enough space on the disk.", ERROR_HANDLE_DISK_FULL
    // (39) "The disk is full.", and Go's ENOSPC text, "no space left on device", which
    // restic's own backends use.
    if says(&[
        "not enough space on the disk",
        "the disk is full",
        "no space left on device",
    ]) {
        return End::DiskFull;
    }
    // ERROR_ACCESS_DENIED (5) "Access is denied.", ERROR_WRITE_PROTECT (19) "The media is
    // write protected.", and Go's `os.ErrPermission` text, "permission denied".
    if says(&[
        "access is denied",
        "media is write protected",
        "permission denied",
    ]) {
        return End::Denied;
    }
    // `check`'s last word when it found damage: "Fatal: repository contains errors".
    if says(&["repository contains errors"]) {
        return End::Damaged;
    }
    // Opening the repository: "Fatal: unable to open repository at <repo>: <why>" and "Fatal:
    // unable to open config file: <why>" (a config that doesn't exist is exit code 10).
    if says(&["unable to open repository at", "unable to open config file"]) {
        return End::CantOpen;
    }
    match code {
        1 => End::Fatal,
        130 => End::Interrupted,
        _ => End::Other,
    }
}

/// `text` (path-free already, [`without_paths`]) as a [`Failure`]'s details: the lock holder
/// out of restic's lock errors, `names` (the PC's and the Windows user's, [`own_names`]) as
/// [`PC_MARK`] and [`USER_MARK`] in any letter case, no control character but line ends (it is
/// printed to a terminal), and at most [`DETAILS_MAX`] characters.
///
/// restic 0.20.0's lock error is "repository is already locked [exclusively ]by PID <n> on
/// <host> by <user> (UID <n>, GID <n>)", then "lock was created at <time> (<age> ago)" and
/// "storage ID <id>": the line is cut at " by PID", and the other two are left out.
pub fn details(text: &str, names: &Names) -> String {
    let mut kept: Vec<&str> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("lock was created at") || trimmed.starts_with("storage ID") {
            continue;
        }
        kept.push(line.find(" by PID").map_or(line, |at| &line[..at]));
    }
    let mut out: String = kept
        .join("\n")
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .collect();
    let mut marks: Vec<(&str, &str)> = names
        .pc
        .iter()
        .map(|n| (n.as_str(), PC_MARK))
        .chain(names.user.iter().map(|n| (n.as_str(), USER_MARK)))
        .filter(|(n, _)| n.chars().count() >= 2)
        .collect();
    // The longer first, so a DNS host name goes whole before its NetBIOS part.
    marks.sort_by_key(|(n, _)| std::cmp::Reverse(n.len()));
    for (name, mark) in marks {
        out = replace_any_case(&out, name, mark);
    }
    if out.chars().count() > DETAILS_MAX {
        out = out.chars().take(DETAILS_MAX).collect::<String>() + "…";
    }
    out
}

/// `text` with each `name`, in any ASCII letter case, made `mark`: a whole name only, not
/// one inside a longer word (a user named "al" leaves "Fatal" whole).
fn replace_any_case(text: &str, name: &str, mark: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let want = name.to_ascii_lowercase();
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let mut out = String::with_capacity(text.len());
    let (mut i, mut from) = (0, 0);
    while let Some(at) = lower[from..].find(&want) {
        let (start, end) = (from + at, from + at + want.len());
        if word(text[..start].chars().next_back()) || word(text[end..].chars().next()) {
            from = start + text[start..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        out.push_str(&text[i..start]);
        out.push_str(mark);
        (i, from) = (end, end);
    }
    out.push_str(&text[i..]);
    out
}

/// The names a [`Failure`]'s details leave out ([`details`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Names {
    /// The PC's: its NetBIOS name (`COMPUTERNAME`) and DNS host name, which restic writes.
    pub pc: Vec<String>,
    /// The Windows user's (`USERNAME`).
    pub user: Vec<String>,
}

/// This PC's [`Names`].
pub fn own_names() -> Names {
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
    Names {
        pc: var("COMPUTERNAME")
            .into_iter()
            .chain(lil_platform::env::dns_host_name())
            .collect(),
        user: var("USERNAME").into_iter().collect(),
    }
}

/// One of restic's `--json` messages the suite reads.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Status(Status),
    Summary(Summary),
    Error(ErrorMessage),
    /// `init`'s: the new repository's id.
    Initialized {
        id: String,
    },
    /// `snapshots`' answer, a JSON array on one line.
    Snapshots(Vec<Snapshot>),
    /// One file or folder `ls` lists.
    Node(Node),
}

/// One backup in `restic snapshots --json` (restic calls it a snapshot). Its host is not read;
/// its `paths` are read by a restore inside the core only, and never leave it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Snapshot {
    pub id: String,
    /// When it was made, RFC 3339 with restic's fraction and the PC's offset.
    pub time: String,
    pub tags: Vec<String>,
    /// The folders it was made of, as this PC writes them (`C:\a\b`).
    pub paths: Vec<String>,
    /// What it holds (restic 0.17 and later).
    pub summary: Option<SnapshotSummary>,
}

/// A file or folder `restic ls --json` lists: its path in the backup (`/C/a/b`), its type
/// (`file`, `dir`, ...) and a file's size.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Node {
    pub path: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub size: u64,
}

/// A snapshot's `summary`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct SnapshotSummary {
    pub total_files_processed: u64,
    pub total_bytes_processed: u64,
}

impl Snapshot {
    /// [`Snapshot::time`] as Unix seconds (the fraction dropped); `None` for a time of another
    /// shape.
    pub fn time_utc(&self) -> Option<i64> {
        let t = self.time.as_str();
        let base = crate::store::parse_rfc3339(&format!("{}Z", t.get(..19)?))?;
        let rest = t.get(19..)?;
        let rest = match rest.strip_prefix('.') {
            Some(fraction) => fraction.trim_start_matches(|c: char| c.is_ascii_digit()),
            None => rest,
        };
        let offset = match rest.as_bytes() {
            [b'Z'] => 0,
            [sign @ (b'+' | b'-'), h1, h2, b':', m1, m2] => {
                let digit = |b: &u8| b.is_ascii_digit().then(|| i64::from(b - b'0'));
                let secs =
                    (digit(h1)? * 10 + digit(h2)?) * 3600 + (digit(m1)? * 10 + digit(m2)?) * 60;
                if *sign == b'+' { secs } else { -secs }
            }
            _ => return None,
        };
        Some(base - offset)
    }
}

/// A `status` message: a running command's progress.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Status {
    /// 0 to 1.
    pub percent_done: f64,
    pub total_files: u64,
    pub files_done: u64,
    pub total_bytes: u64,
    pub bytes_done: u64,
    pub error_count: u64,
}

/// A `summary` message: what a backup did. `snapshot_id` maps restic's own field.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Summary {
    pub snapshot_id: Option<String>,
    pub files_new: u64,
    pub files_changed: u64,
    pub files_unmodified: u64,
    pub data_added: u64,
    pub total_files_processed: u64,
    pub total_bytes_processed: u64,
}

/// An `error` message: a file restic couldn't read (`item`), or another error. Its `message`
/// and `item` may hold paths: they are for the Backups panel on this PC, never a log line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorMessage {
    pub message: String,
    pub during: Option<String>,
    pub item: Option<String>,
}

/// restic's `error` field: an object with a `message` (restic 0.17 and later), or a string.
fn error_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Object(o) => o.get("message").and_then(Value::as_str).map(str::to_string),
        _ => None,
    }
}

/// The message one line of restic's stdout holds, if it is one the suite reads.
fn parse_line(line: &str) -> Option<Message> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    if v.is_array() {
        return serde_json::from_value(v).ok().map(Message::Snapshots);
    }
    match v.get("message_type")?.as_str()? {
        "status" => serde_json::from_value(v).ok().map(Message::Status),
        "summary" => serde_json::from_value(v).ok().map(Message::Summary),
        "error" => Some(Message::Error(ErrorMessage {
            message: v.get("error").and_then(error_text).unwrap_or_default(),
            during: v.get("during").and_then(Value::as_str).map(str::to_string),
            item: v.get("item").and_then(Value::as_str).map(str::to_string),
        })),
        "initialized" => Some(Message::Initialized {
            id: v.get("id")?.as_str()?.to_string(),
        }),
        "node" => serde_json::from_value(v).ok().map(Message::Node),
        _ => None,
    }
}

/// restic's stdout as it arrives, in pieces that may end anywhere: each whole line that holds
/// a message the suite reads is delivered once; anything else (a line that isn't JSON, a
/// message type the suite doesn't read) is skipped.
#[derive(Debug, Default)]
pub struct Decoder {
    partial: String,
}

impl Decoder {
    /// Takes the next piece of output.
    pub fn push(&mut self, piece: &str, out: &mut dyn FnMut(Message)) {
        self.partial.push_str(piece);
        while let Some(end) = self.partial.find('\n') {
            let line: String = self.partial.drain(..=end).collect();
            if let Some(m) = parse_line(&line) {
                out(m);
            }
        }
    }

    /// The output has ended: a last line without its line end is read too.
    pub fn finish(&mut self, out: &mut dyn FnMut(Message)) {
        let line = std::mem::take(&mut self.partial);
        if let Some(m) = parse_line(&line) {
            out(m);
        }
    }
}

/// restic's last JSON error message in its stderr: its `exit_error` (restic 0.17 and later
/// write fatal errors so with `--json`) or an `error` line.
fn last_stderr_error(stderr: &str) -> Option<String> {
    stderr
        .lines()
        .filter_map(|l| {
            let v: Value = serde_json::from_str(l.trim()).ok()?;
            match v.get("message_type")?.as_str()? {
                "exit_error" => v.get("message").and_then(Value::as_str).map(str::to_string),
                "error" => v.get("error").and_then(error_text),
                _ => None,
            }
        })
        .next_back()
}

/// Ends a path at a quote, a line end or a tab, at `": "` (restic's `<op> <path>: <error>`), or
/// at a character no Windows path holds. An apostrophe followed by a letter or digit is part of
/// a name (`O'Brien`), not the quote that ends it.
fn path_ends_at(rest: &str) -> usize {
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' if bytes.get(i + 1).is_some_and(u8::is_ascii_alphanumeric) => i += 1,
            b'"' | b'\'' | b'\n' | b'\r' | b'\t' | b'<' | b'>' | b'|' | b'*' | b'?' => return i,
            b':' if i + 1 == bytes.len() || bytes[i + 1] == b' ' => return i,
            _ => i += 1,
        }
    }
    i
}

/// Where a path starts at byte `i` of `text`: a drive (`X:\`, `X:/`), a UNC or device path
/// (`\\`, `//`), a path rooted with no drive (`\Users\x`), or restic's own form of a Windows
/// path (`/X/`), at the start of a word or straight after `:`, `<`, `>` or `{`
/// (`Stat:C:\x`). After a `:`, `//` is a URL's (`http://`), not a path.
fn path_starts_at(text: &str, i: usize) -> bool {
    let b = text.as_bytes();
    let before = i.checked_sub(1).map(|k| b[k]);
    let word_start = matches!(
        before,
        None | Some(
            b' ' | b'"'
                | b'\''
                | b'('
                | b'['
                | b'='
                | b'\t'
                | b'\n'
                | b','
                | b':'
                | b'<'
                | b'>'
                | b'{'
        )
    );
    if !word_start {
        return false;
    }
    let at = |k: usize| b.get(i + k).copied();
    let drive = at(0).is_some_and(|c| c.is_ascii_alphabetic())
        && at(1) == Some(b':')
        && matches!(at(2), Some(b'\\' | b'/'));
    let unc = at(0) == Some(b'\\') && at(1) == Some(b'\\');
    let slash_unc = at(0) == Some(b'/')
        && at(1) == Some(b'/')
        && at(2).is_some_and(|c| c.is_ascii_alphanumeric())
        && before != Some(b':');
    let rooted = at(0) == Some(b'\\') && at(1).is_some_and(|c| c.is_ascii_alphanumeric());
    let restic_form = at(0) == Some(b'/')
        && at(1).is_some_and(|c| c.is_ascii_alphabetic())
        && at(2) == Some(b'/');
    // A file URL (`file://C:/x`, `file:///C:/x`, `file://server/share`), scheme and all.
    let file_url = b.len() >= i + 6 && b[i..i + 6].eq_ignore_ascii_case(b"file:/");
    drive || unc || slash_unc || rooted || restic_form || file_url
}

/// Where a path that starts at byte `i` of `text` straight after a quote (`'` or `"`) ends: on
/// its line, up to `": "` (restic's `<op> <path>: <error>`) or the line's end, at a closing
/// quote only when nothing but whitespace follows it there, so a quote inside a name
/// (`'Rock 'n' Roll'`, `O'Brien`) stays in the path; else at that `": "` or the line's end:
/// more is scrubbed then, never less. `None` when it doesn't follow a quote.
fn quoted_end(text: &str, i: usize) -> Option<usize> {
    let q = *text.as_bytes().get(i.checked_sub(1)?)?;
    if q != b'\'' && q != b'"' {
        return None;
    }
    let rest = &text[i..];
    let line = &rest[..rest.find(['\n', '\r']).unwrap_or(rest.len())];
    let upto = &line[..line.find(": ").unwrap_or(line.len())];
    // Only a quote with nothing but whitespace after it closes: any other is the name's own.
    let close = upto.trim_end().strip_suffix(q as char).map(str::len);
    Some(i + close.unwrap_or(upto.len()))
}

/// `text` with every path replaced by [`PATH_MARK`]: first each of `known` (the repository, the
/// cache folder, the call's arguments that are paths), wherever it appears, then any absolute
/// path (Appendix L: `backup.tool`'s message has no path).
pub fn without_paths(text: &str, known: &[&Path]) -> String {
    let mut known: Vec<String> = known
        .iter()
        .map(|p| {
            p.to_string_lossy()
                .trim_end_matches(['\\', '/'])
                .to_string()
        })
        .filter(|p| p.len() >= 3)
        .collect();
    known.sort_by_key(|p| std::cmp::Reverse(p.len()));
    let mut out = text.to_string();
    for k in &known {
        out = out.replace(k.as_str(), PATH_MARK);
        out = out.replace(&k.replace('\\', "/"), PATH_MARK);
    }
    let mut scrubbed = String::with_capacity(out.len());
    let mut i = 0;
    while i < out.len() {
        // A known path's mark followed by more of a path (a file inside the repository).
        if out[i..].starts_with(PATH_MARK)
            && matches!(out.as_bytes().get(i + PATH_MARK.len()), Some(b'\\' | b'/'))
        {
            let rest = i + PATH_MARK.len();
            scrubbed.push_str(PATH_MARK);
            i = rest + path_ends_at(&out[rest..]);
            continue;
        }
        if path_starts_at(&out, i) {
            // `\\?\` and `\\.\` start a device path: their `?` and `.` are part of it.
            let skip = if out[i..].starts_with("\\\\?\\") || out[i..].starts_with("\\\\.\\") {
                4
            } else {
                0
            };
            let end = match quoted_end(&out, i) {
                Some(end) => end,
                None => i + skip + path_ends_at(&out[i + skip..]),
            };
            scrubbed.push_str(PATH_MARK);
            i = end;
            continue;
        }
        let c = out[i..].chars().next().expect("i is a char boundary");
        scrubbed.push(c);
        i += c.len_utf8();
    }
    scrubbed
}

/// One restic command for one repository (module docs).
#[derive(Debug, Clone)]
pub struct Restic {
    exe: PathBuf,
    /// What `exe` must be before it is run ([`super::pin::check`]).
    pin: super::pin::Pin,
    repo: RepoAddr,
    cache_dir: PathBuf,
    password_command: Vec<String>,
    extra_env: SecretEnv,
    recorder: Recorder,
    within: Duration,
    cancel: Option<tokio_util::sync::CancellationToken>,
}

impl Restic {
    /// restic at `exe`, run only while it matches `pin` ([`super::pin::check`]), for `repo`,
    /// its cache in `cache_dir` (`<local>\cache\restic\`, Appendix L), its password from
    /// `password_command` ([`password_command`]), and `extra_env` in its environment only.
    /// Each restic it runs is recorded with `operation`, so its password command is answered
    /// while the operation is open, and only then.
    pub fn new(
        exe: PathBuf,
        pin: super::pin::Pin,
        repo: RepoAddr,
        cache_dir: PathBuf,
        password_command: Vec<String>,
        extra_env: SecretEnv,
        operation: &super::secret::Operation,
    ) -> Restic {
        Restic {
            exe,
            pin,
            repo,
            cache_dir,
            password_command,
            extra_env,
            recorder: operation.recorder(),
            within: RUN_LIMIT,
            cancel: None,
        }
    }

    /// Stops each call, killing restic, at the first line it prints once `cancel` is
    /// cancelled ([`Outcome::Cancelled`]).
    #[must_use]
    pub fn cancelled_by(mut self, cancel: tokio_util::sync::CancellationToken) -> Restic {
        self.cancel = Some(cancel);
        self
    }

    /// [`Restic::run`] under OPS-081: on a stale lock (exit code 11) `restic unlock`, never with
    /// `--remove-all`, then one retry of the call; a second 11 is [`Outcome::Failed`]
    /// (`backup.tool`) as [`End::Locked`].
    pub fn run_unlocking<A: AsRef<OsStr>>(
        &self,
        args: &[A],
        mut on_message: impl FnMut(Message),
    ) -> Outcome {
        self.unlocking(|| self.run(args, &mut on_message))
    }

    /// [`Restic::run_text`] under OPS-081, as [`Restic::run_unlocking`]: the text is the last
    /// attempt's.
    pub fn run_text_unlocking<A: AsRef<OsStr>>(&self, args: &[A]) -> (Outcome, String) {
        let mut text = String::new();
        let outcome = self.unlocking(|| {
            let (outcome, printed) = self.run_text(args);
            text = printed;
            outcome
        });
        (outcome, text)
    }

    /// `attempt`, and on a stale lock `restic unlock` and `attempt` once more (OPS-081).
    fn unlocking(&self, mut attempt: impl FnMut() -> Outcome) -> Outcome {
        match attempt() {
            Outcome::Locked => {}
            other => return other,
        }
        let unlocked = self.run(&["unlock"], |_| {});
        tracing::info!(
            unlocked = matches!(unlocked, Outcome::Ok),
            "restic met a stale lock; unlocked it, and the call runs once more"
        );
        match attempt() {
            Outcome::Locked => Outcome::Failed(Failure::new(End::Locked, "")),
            other => other,
        }
    }

    /// A shorter limit than [`RUN_LIMIT`] (tests).
    #[must_use]
    pub fn within(mut self, within: Duration) -> Restic {
        self.within = within;
        self
    }

    /// The whole argument list of a call with `args`: the global flags, then `args`.
    fn command_line(&self, args: &[&OsStr]) -> Option<Vec<OsString>> {
        let password_command = quoted(&self.password_command)?;
        let mut all: Vec<OsString> = vec![
            "--json".into(),
            "--repo".into(),
            self.repo.arg().to_owned(),
            "--cache-dir".into(),
            self.cache_dir.as_os_str().to_owned(),
            "--password-command".into(),
            password_command.into(),
        ];
        all.extend(args.iter().map(|a| (*a).to_owned()));
        Some(all)
    }

    /// Runs restic with `args` (a subcommand and its own arguments), each message it prints
    /// going to `on_message` as it comes, and maps how it ended.
    pub fn run<A: AsRef<OsStr>>(&self, args: &[A], on_message: impl FnMut(Message)) -> Outcome {
        self.run_with(args, on_message, &mut |_| {})
    }

    /// [`Restic::run`] for a command whose output isn't messages (`dump`): how it ended and
    /// everything it printed, its lines joined by line ends.
    pub fn run_text<A: AsRef<OsStr>>(&self, args: &[A]) -> (Outcome, String) {
        let mut text = String::new();
        let outcome = self.run_with(args, |_| {}, &mut |line| {
            text.push_str(line);
            text.push('\n');
        });
        (outcome, text)
    }

    fn run_with<A: AsRef<OsStr>>(
        &self,
        args: &[A],
        mut on_message: impl FnMut(Message),
        on_line: &mut dyn FnMut(&str),
    ) -> Outcome {
        let args: Vec<&OsStr> = args.iter().map(AsRef::as_ref).collect();
        let subcommand = args
            .first()
            .and_then(|a| a.to_str())
            .filter(|a| !a.is_empty() && a.bytes().all(|b| b.is_ascii_lowercase()))
            .unwrap_or("?")
            .to_string();
        let known: Vec<&Path> = std::iter::once(self.repo.path())
            .chain(std::iter::once(self.cache_dir.as_path()))
            .chain(args.iter().map(Path::new).filter(|p| p.is_absolute()))
            .collect();
        let names = own_names();
        let failed = |end: End, text: String| {
            Outcome::Failed(Failure::new(
                end,
                details(&without_paths(&text, &known), &names),
            ))
        };
        // A restic.exe that is missing, reached through a link, isn't the pinned one or can't
        // be read is never run (OPS-049); the checked file is held against writes until
        // restic has started, which is started by the file's canonical path.
        let (spawn, mut held) = match super::pin::hold(&self.exe, &self.pin) {
            Ok(held) => (held.path().to_path_buf(), Some(held)),
            Err(state) => {
                let (words, why) = match state {
                    super::pin::ExeState::Missing => (super::pin::MISSING, "missing"),
                    super::pin::ExeState::Linked => (super::pin::LINKED, "linked"),
                    super::pin::ExeState::Unreadable => (super::pin::UNREADABLE, "unreadable"),
                    _ => (super::pin::MISMATCH, "mismatch"),
                };
                tracing::warn!(
                    subcommand,
                    why,
                    "restic.exe failed its pin check; it isn't run"
                );
                return Outcome::Failed(Failure::new(End::Exe(words), ""));
            }
        };
        let Some(command_line) = self.command_line(&args) else {
            return failed(
                End::NotStarted,
                "Its password command can't be given to it.".into(),
            );
        };
        if let Err(e) = crate::store::fsops::ensure_dir(&self.cache_dir) {
            return failed(
                End::NotStarted,
                format!("Its cache folder can't be made: {e}"),
            );
        }
        let env: Vec<(OsString, OsString)> = self
            .extra_env
            .vars()
            .iter()
            .map(|(n, v)| (OsString::from(n), OsString::from(v.expose())))
            .collect();
        let command_line: Vec<&OsStr> = command_line.iter().map(OsString::as_os_str).collect();

        let mut decoder = Decoder::default();
        let mut unread: Vec<PathBuf> = Vec::new();
        let mut last_error: Option<String> = None;
        let mut deliver = |m: Message| {
            if let Message::Error(e) = &m {
                if let Some(item) = &e.item {
                    unread.push(PathBuf::from(item));
                }
                if !e.message.is_empty() {
                    last_error = Some(e.message.clone());
                }
            }
            on_message(m);
        };
        let mut pid = None;
        let started_at = Instant::now();
        let ran = lil_platform::process::run_hidden_streaming_observed(
            &spawn,
            &command_line,
            &self.cache_dir,
            &env,
            REMOVED_VARS,
            b"",
            self.within,
            &mut |p, created| {
                drop(held.take());
                pid = Some(p);
                self.recorder.started(Started { pid: p, created });
            },
            &mut |line| {
                if self
                    .cancel
                    .as_ref()
                    .is_some_and(tokio_util::sync::CancellationToken::is_cancelled)
                {
                    return ControlFlow::Break(());
                }
                on_line(line);
                decoder.push(line, &mut deliver);
                decoder.push("\n", &mut deliver);
                ControlFlow::Continue(())
            },
        );
        decoder.finish(&mut deliver);
        drop(env);
        if let Some(p) = pid {
            self.recorder.ended(p);
        }
        let ms = u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX);
        let streamed = match ran {
            Ok(streamed) => streamed,
            Err(e) => {
                tracing::warn!(subcommand, ms, error_kind = ?e.kind(), "restic could not start");
                return failed(End::NotStarted, format!("It could not start: {}", e.kind()));
            }
        };
        tracing::info!(subcommand, code = ?streamed.code, ms, "restic ran");
        if streamed.stopped {
            return Outcome::Cancelled;
        }
        let last = last_stderr_error(&streamed.stderr).or(last_error);
        match streamed.code {
            Some(0) => Outcome::Ok,
            Some(3) => Outcome::Partial(unread),
            Some(10) => Outcome::NoRepo,
            Some(11) => Outcome::Locked,
            Some(12) => Outcome::WrongPassword,
            Some(code) => {
                let text = last.unwrap_or_else(|| format!("restic ended with code {code}."));
                failed(end_of(code, &text), text)
            }
            // Killed for running past its limit: the callback's stop was handled above.
            None => failed(End::TimedOut, String::new()),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::backup::secret::{Operations, Secret};
    use crate::store::fsops::{ensure_dir, write_file_atomic};

    const DST: &str = "dst_0123abcd";

    /// The stand-in `restic` in a temporary folder: its script, its log, the repository and the
    /// cache folder.
    struct StandIn {
        dir: tempfile::TempDir,
        /// The operation its restics run in.
        op: crate::backup::secret::Operation,
    }

    impl StandIn {
        fn new(script: serde_json::Value) -> StandIn {
            let dir = tempfile::tempdir().unwrap();
            write_file_atomic(
                &dir.path().join("script.json"),
                script.to_string().as_bytes(),
            )
            .unwrap();
            StandIn {
                dir,
                op: Operations::new().open(DST, None),
            }
        }

        fn restic(&self, extra: SecretEnv) -> Restic {
            self.restic_in(extra, &self.op)
        }

        fn restic_in(&self, extra: SecretEnv, op: &crate::backup::secret::Operation) -> Restic {
            let extra = extra
                .with(
                    "LIL_TEST_RESTIC_SCRIPT",
                    Secret::new(self.dir.path().join("script.json").display().to_string()),
                )
                .with(
                    "LIL_TEST_RESTIC_LOG",
                    Secret::new(self.dir.path().join("calls.jsonl").display().to_string()),
                );
            let exe = lil_testkit::ensure_built().test_restic.clone();
            Restic::new(
                exe.clone(),
                crate::backup::pin::Pin::for_tests_of_file(&exe),
                RepoAddr::Folder(self.dir.path().join("repo")),
                self.dir.path().join("cache").join("restic"),
                password_command(Path::new(r"C:\Program Files\LILITH\lil.exe"), DST),
                extra,
                op,
            )
            .within(Duration::from_secs(60))
        }

        fn log(&self) -> String {
            std::fs::read_to_string(self.dir.path().join("calls.jsonl")).unwrap_or_default()
        }

        fn calls(&self) -> Vec<Value> {
            self.log()
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect()
        }
    }

    fn row(args: &[&str], stdout: &[&str], exit: i32) -> Value {
        json!({ "args_contain": args, "stdout": stdout, "exit": exit })
    }

    /// Each exit code maps to its outcome; an unknown one is `Failed`.
    #[test] // spec: OPS-076, OPS-081
    fn each_exit_code_maps_to_its_outcome() {
        let error = r#"{"message_type":"error","error":{"message":"open C:\\ws\\a.txt: access denied"},"during":"archival","item":"C:\\ws\\a.txt"}"#;
        let stand_in = StandIn::new(json!([
            row(&["ok"], &[], 0),
            row(&["partial"], &[error], 3),
            row(&["norepo"], &[], 10),
            row(&["locked"], &[], 11),
            row(&["wrong"], &[], 12),
            row(
                &["fatal"],
                &[r#"{"message_type":"error","error":{"message":"Fatal: it broke"}}"#],
                1
            ),
            row(&["unknown"], &[], 99),
        ]));
        let restic = stand_in.restic(SecretEnv::none());
        let run = |arg: &str| restic.run(&[arg], |_| {});
        assert_eq!(run("ok"), Outcome::Ok);
        assert_eq!(
            run("partial"),
            Outcome::Partial(vec![PathBuf::from(r"C:\ws\a.txt")])
        );
        assert_eq!(run("norepo"), Outcome::NoRepo);
        assert_eq!(run("locked"), Outcome::Locked);
        assert_eq!(run("wrong"), Outcome::WrongPassword);
        assert_eq!(
            run("fatal"),
            Outcome::Failed(Failure::new(End::Fatal, "Fatal: it broke"))
        );
        assert_eq!(
            run("unknown"),
            Outcome::Failed(Failure::new(End::Other, "restic ended with code 99."))
        );
        // The global flags come first, then the call's own arguments.
        let calls = stand_in.calls();
        let args: Vec<&str> = calls[0]["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap())
            .collect();
        let repo = stand_in.dir.path().join("repo").display().to_string();
        let cache = stand_in
            .dir
            .path()
            .join("cache")
            .join("restic")
            .display()
            .to_string();
        assert_eq!(
            args,
            [
                "--json",
                "--repo",
                repo.as_str(),
                "--cache-dir",
                cache.as_str(),
                "--password-command",
                r#""C:\Program Files\LILITH\lil.exe" "backup" "password-command" "dst_0123abcd""#,
                "ok",
            ]
        );
    }

    /// A restic.exe that isn't the pinned one is never started: the call fails in the pin's
    /// words and the stand-in records no call.
    #[test] // spec: OPS-049
    fn an_exe_that_doesnt_match_its_pin_is_never_run() {
        let s = StandIn::new(json!([row(&["snapshots"], &["[]"], 0)]));
        let exe = lil_testkit::ensure_built().test_restic.clone();
        let restic = Restic::new(
            exe,
            crate::backup::pin::Pin::expecting(&"0".repeat(64)),
            RepoAddr::Folder(s.dir.path().join("repo")),
            s.dir.path().join("cache").join("restic"),
            password_command(Path::new(r"C:\Program Files\LILITH\lil.exe"), DST),
            SecretEnv::none().with(
                "LIL_TEST_RESTIC_LOG",
                Secret::new(s.dir.path().join("calls.jsonl").display().to_string()),
            ),
            &s.op,
        );
        assert_eq!(
            restic.run(&["snapshots"], |_| {}),
            Outcome::Failed(Failure::new(End::Exe(crate::backup::pin::MISMATCH), ""))
        );
        assert!(s.calls().is_empty(), "restic ran: {:?}", s.calls());
        let missing = Restic::new(
            s.dir.path().join("no restic.exe"),
            crate::backup::pin::Pin::compiled(),
            RepoAddr::Folder(s.dir.path().join("repo")),
            s.dir.path().join("cache").join("restic"),
            password_command(Path::new(r"C:\Program Files\LILITH\lil.exe"), DST),
            SecretEnv::none(),
            &s.op,
        );
        assert!(
            matches!(missing.run(&["snapshots"], |_| {}), Outcome::Failed(Failure { end: End::Exe(words), .. }) if words.starts_with("restic.exe is missing;")),
        );
    }

    /// A call that runs past its limit is killed and fails as [`End::TimedOut`].
    #[test] // spec: OPS-049
    fn a_call_past_its_limit_is_stopped() {
        let stand_in = StandIn::new(json!([{
            "args_contain": ["snapshots"],
            "stdout": ["[]", "[]"],
            "line_ms": 30_000,
            "exit": 0
        }]));
        let outcome = stand_in
            .restic(SecretEnv::none())
            .within(Duration::from_millis(500))
            .run(&["snapshots"], |_| {});
        assert_eq!(outcome, Outcome::Failed(Failure::new(End::TimedOut, "")));
    }

    #[test] // spec: OPS-049
    fn messages_reach_the_callback() {
        let stand_in = StandIn::new(json!([row(
            &["backup"],
            &[
                r#"{"message_type":"status","percent_done":0.5,"files_done":1}"#,
                "not json",
                r#"{"message_type":"summary","snapshot_id":"abc","data_added":7}"#,
            ],
            0
        )]));
        let mut seen = Vec::new();
        let outcome = stand_in
            .restic(SecretEnv::none())
            .run(&["backup"], |m| seen.push(m));
        assert_eq!(outcome, Outcome::Ok);
        assert!(
            matches!(&seen[0], Message::Status(s) if s.files_done == 1),
            "{seen:?}"
        );
        assert!(
            matches!(&seen[1], Message::Summary(s) if s.snapshot_id.as_deref() == Some("abc") && s.data_added == 7),
            "{seen:?}"
        );
        assert_eq!(seen.len(), 2);
    }

    /// The child gets the password only through `--password-command`, and an access key only
    /// as a variable of its own environment: neither is in its arguments, the key's value is in
    /// no logged argument, no `RESTIC_*` variable reaches it, and this process's environment
    /// never holds the key.
    #[test] // spec: OPS-050, OPS-090
    fn secrets_reach_the_child_only_as_the_password_command_and_its_environment() {
        let key = "KEYVALUE-must-not-appear-0123456789";
        let stand_in = StandIn::new(json!([row(&["snapshots"], &["[]"], 0)]));
        let restic = stand_in
            .restic(SecretEnv::none().with("LIL_TEST_ACCESS_KEY", Secret::new(key.to_string())));
        assert_eq!(restic.run(&["snapshots"], |_| {}), Outcome::Ok);
        let log = stand_in.log();
        assert!(!log.contains(key), "{log}");
        let calls = stand_in.calls();
        let env: Vec<&str> = calls[0]["env"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_str().unwrap())
            .collect();
        assert!(env.contains(&"LIL_TEST_ACCESS_KEY"), "{env:?}");
        assert!(
            !env.iter()
                .any(|n| n.to_ascii_uppercase().starts_with("RESTIC_")),
            "{env:?}"
        );
        let args = calls[0]["args"].as_array().unwrap();
        let at = args
            .iter()
            .position(|a| a == "--password-command")
            .expect("--password-command is given");
        assert!(args[at + 1].as_str().unwrap().contains("password-command"));
        assert!(!args.iter().any(|a| a.as_str().unwrap().contains(key)));
        assert!(std::env::var_os("LIL_TEST_ACCESS_KEY").is_none());
        assert!(!format!("{restic:?}").contains(key));
    }

    /// A failure's details have no path in it, though restic's error named the repository and
    /// a file.
    #[test] // spec: OPS-076
    fn a_failed_message_has_no_path() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir
            .path()
            .join("repo")
            .display()
            .to_string()
            .replace('\\', "\\\\");
        let line = format!(
            r#"{{"message_type":"error","error":{{"message":"Fatal: unable to open config file: Stat: CreateFile {repo}\\config: denied; also D:\\other\\x.txt: gone"}}}}"#
        );
        let stand_in = StandIn::new(json!([row(&["check"], &[&line], 1)]));
        let mut restic = stand_in.restic(SecretEnv::none());
        restic.repo = RepoAddr::Folder(dir.path().join("repo"));
        match restic.run(&["check"], |_| {}) {
            Outcome::Failed(Failure { end, details }) => {
                assert_eq!(end, End::CantOpen);
                assert_eq!(
                    details,
                    "Fatal: unable to open config file: Stat: CreateFile <path>: denied; also <path>: gone"
                );
            }
            other => panic!("{other:?}"),
        }
    }

    /// Each restic run for an operation is recorded for the guard while it runs (by its
    /// process id and creation time), and leaves the record when it exits.
    #[test] // spec: OPS-050
    fn a_restic_is_recorded_for_its_operation_while_it_runs() {
        let stand_in = StandIn::new(json!([row(
            &["snapshots"],
            &[r#"{"message_type":"status","percent_done":0.1}"#],
            0
        )]));
        let ops = Operations::new();
        let op = ops.open(DST, Some(Secret::new("P".into())));
        let restic = stand_in.restic_in(SecretEnv::none(), &op);
        let mut during = Vec::new();
        assert_eq!(
            restic.run(&["snapshots"], |_| during = ops.restics_of(DST)),
            Outcome::Ok
        );
        assert_eq!(during.len(), 1, "{during:?}");
        assert_ne!(during[0].pid, std::process::id());
        assert!(during[0].created > 0);
        assert!(ops.restics_of(DST).is_empty());
        // The stand-in's parent is this process: the runner starts it directly.
        assert_eq!(stand_in.calls()[0]["parent"], std::process::id());
    }

    /// With the real restic 0.20.0 (`lil dev fetch-tools`): restic runs `--password-command`
    /// itself, with no shell in between, so the command's parent is the very restic the runner
    /// started and recorded for the operation (the guard's premise, Appendix L), and it gets its
    /// arguments as the runner quoted them, from a folder whose name has a space. The password it
    /// prints opens the repository it made; another doesn't (exit code 12).
    #[test] // spec: OPS-049, OPS-050
    #[ignore = "restic"]
    fn the_real_restic_runs_the_password_command_directly() {
        let exe = lil_platform::env::dev_tool_path("restic").unwrap();
        assert!(
            exe.is_file(),
            "{} is missing: run lil dev fetch-tools",
            exe.display()
        );
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("a folder");
        ensure_dir(&bin).unwrap();
        let command = bin.join("password command.exe");
        let stand_in = std::fs::read(&lil_testkit::ensure_built().test_restic).unwrap();
        write_file_atomic(&command, &stand_in).unwrap();
        let script = |name: &str, password: &str| {
            let path = dir.path().join(name);
            write_file_atomic(
                &path,
                json!([row(&["password-command"], &[password], 0)])
                    .to_string()
                    .as_bytes(),
            )
            .unwrap();
            path
        };
        let right = script(
            "right.json",
            "CORRECTHORSEBATTERYSTAPLE234567ABCDEFGHIJKLMNOPQRSTU",
        );
        let wrong = script("wrong.json", "SOMETHINGELSEENTIRELY");
        let log = dir.path().join("calls.jsonl");
        let ops = Operations::new();
        let op = ops.open(DST, None);
        let restic = |script: &Path| {
            Restic::new(
                exe.clone(),
                crate::backup::pin::Pin::compiled(),
                RepoAddr::Folder(dir.path().join("repo")),
                dir.path().join("cache").join("restic"),
                password_command(&command, DST),
                SecretEnv::none()
                    .with(
                        "LIL_TEST_RESTIC_SCRIPT",
                        Secret::new(script.display().to_string()),
                    )
                    .with(
                        "LIL_TEST_RESTIC_LOG",
                        Secret::new(log.display().to_string()),
                    ),
                &op,
            )
            .within(Duration::from_secs(120))
        };
        assert_eq!(restic(&right).run(&["init"], |_| {}), Outcome::Ok);
        let started = ops.history_of(DST);
        assert_eq!(started.len(), 1, "{started:?}");
        let calls: Vec<Value> = std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert!(!calls.is_empty(), "restic never ran the password command");
        for call in &calls {
            assert_eq!(
                call["parent"], started[0].pid,
                "the password command's parent is the restic the runner started: {call}"
            );
            assert_eq!(
                call["args"],
                json!(["backup", "password-command", DST]),
                "{call}"
            );
        }
        assert_eq!(restic(&right).run(&["snapshots"], |_| {}), Outcome::Ok);
        assert_eq!(
            restic(&wrong).run(&["snapshots"], |_| {}),
            Outcome::WrongPassword
        );
    }

    fn decode(pieces: &[&str]) -> Vec<Message> {
        let mut out = Vec::new();
        let mut d = Decoder::default();
        for p in pieces {
            d.push(p, &mut |m| out.push(m));
        }
        d.finish(&mut |m| out.push(m));
        out
    }

    /// A `status` stream whose lines arrive in pieces that end anywhere, even inside a
    /// number, is read line by line; other lines are skipped.
    #[test] // spec: OPS-049
    fn a_status_stream_is_parsed_across_split_lines() {
        let one = r#"{"message_type":"status","percent_done":0.25,"total_files":8,"files_done":2,"total_bytes":800,"bytes_done":200}"#;
        let two = r#"{"message_type":"status","percent_done":0.5,"files_done":4,"error_count":1}"#;
        let summary = r#"{"message_type":"summary","snapshot_id":"abc123","data_added":42,"files_new":3,"total_files_processed":8,"total_bytes_processed":800}"#;
        let all =
            format!("{one}\nnot json\n{two}\r\n{{\"message_type\":\"verbose_status\"}}\n{summary}");
        // Every split point, and one piece per byte.
        let expected = decode(&[&all]);
        assert_eq!(expected.len(), 3, "{expected:?}");
        for at in 1..all.len() {
            if all.is_char_boundary(at) {
                assert_eq!(decode(&[&all[..at], &all[at..]]), expected, "split at {at}");
            }
        }
        let bytes: Vec<String> = all.chars().map(String::from).collect();
        let pieces: Vec<&str> = bytes.iter().map(String::as_str).collect();
        assert_eq!(decode(&pieces), expected);
        match &expected[0] {
            Message::Status(s) => {
                assert!((s.percent_done - 0.25).abs() < f64::EPSILON);
                assert_eq!((s.total_files, s.files_done, s.bytes_done), (8, 2, 200));
            }
            m => panic!("{m:?}"),
        }
        match &expected[1] {
            Message::Status(s) => assert_eq!((s.files_done, s.error_count), (4, 1)),
            m => panic!("{m:?}"),
        }
        match &expected[2] {
            Message::Summary(s) => {
                assert_eq!(s.snapshot_id.as_deref(), Some("abc123"));
                assert_eq!((s.data_added, s.files_new), (42, 3));
            }
            m => panic!("{m:?}"),
        }
    }

    #[test] // spec: OPS-076
    fn error_messages_carry_their_item_and_text() {
        let lines = decode(&[
            r#"{"message_type":"error","error":{"message":"open C:\\ws\\a.txt: access denied"},"during":"archival","item":"C:\\ws\\a.txt"}"#,
            "\n",
            r#"{"message_type":"error","error":"plain text","item":"C:\\ws\\b.txt"}"#,
            "\n",
        ]);
        assert_eq!(
            lines,
            [
                Message::Error(ErrorMessage {
                    message: r"open C:\ws\a.txt: access denied".into(),
                    during: Some("archival".into()),
                    item: Some(r"C:\ws\a.txt".into()),
                }),
                Message::Error(ErrorMessage {
                    message: "plain text".into(),
                    during: None,
                    item: Some(r"C:\ws\b.txt".into()),
                }),
            ]
        );
        assert_eq!(
            last_stderr_error(
                "noise\n{\"message_type\":\"exit_error\",\"code\":1,\"message\":\"Fatal: first\"}\n{\"message_type\":\"exit_error\",\"code\":1,\"message\":\"Fatal: last\"}\n"
            )
            .as_deref(),
            Some("Fatal: last")
        );
        assert_eq!(last_stderr_error("Fatal: not json"), None);
    }

    /// Each end restic 0.20.0 tells by its exit code or a stable error form gets its
    /// own [`End`], and anything else is [`End::Other`].
    #[test] // spec: OPS-076
    fn each_recognised_end_is_told() {
        for (code, text, end) in [
            (1, "Fatal: it broke", End::Fatal),
            (130, "", End::Interrupted),
            (
                1,
                "Fatal: unable to save snapshot: write <path>: There is not enough space on the disk.",
                End::DiskFull,
            ),
            (1, "write <path>: The disk is full.", End::DiskFull),
            (1, "sftp: no space left on device", End::DiskFull),
            (1, "open <path>: Access is denied.", End::Denied),
            (
                1,
                "mkdir <path>: The media is write protected.",
                End::Denied,
            ),
            (1, "open <path>: permission denied", End::Denied),
            (1, "Fatal: repository contains errors", End::Damaged),
            (
                1,
                "Fatal: unable to open repository at <path>: it is gone",
                End::CantOpen,
            ),
            (
                1,
                "Fatal: unable to open config file: Stat: <path>: Access is denied.",
                End::Denied,
            ),
            (
                1,
                "Fatal: unable to open config file: it broke",
                End::CantOpen,
            ),
            (2, "panic: runtime error", End::Other),
            (99, "restic ended with code 99.", End::Other),
        ] {
            assert_eq!(end_of(code, text), end, "{code} {text}");
        }
    }

    /// A failure's details leave out the PC's and the Windows user's names, in any
    /// letter case, and the lock holder of restic's lock error, and are capped.
    #[test] // spec: OPS-076
    fn details_leave_out_the_pc_the_user_and_the_lock_holder() {
        let names = Names {
            pc: vec!["DESKTOP-AB12".into(), "desktop-ab12.home.example".into()],
            user: vec!["someone".into()],
        };
        assert_eq!(
            details(
                "open \\\\desktop-ab12.home.example\\share failed on DESKTOP-ab12 for SomeOne",
                &names
            ),
            "open \\\\<pc>\\share failed on <pc> for <user>"
        );
        let locked = "unable to create lock in backend: repository is already locked \
                      exclusively by PID 4242 on DESKTOP-AB12 by DESKTOP-AB12\\someone (UID 0, \
                      GID 0)\nlock was created at 2026-12-20 10:00:00 (5m0s ago)\nstorage ID \
                      0a1b2c3d";
        assert_eq!(
            details(locked, &names),
            "unable to create lock in backend: repository is already locked exclusively"
        );
        // A whole name only: one inside a longer word stays.
        let short = Names {
            pc: vec![],
            user: vec!["al".into()],
        };
        assert_eq!(
            details("Fatal: al's lock, AL-2", &short),
            "Fatal: <user>'s lock, <user>-2"
        );
        let long = "x".repeat(DETAILS_MAX + 10);
        let cut = details(&long, &names);
        assert_eq!(cut.chars().count(), DETAILS_MAX + 1);
        assert!(cut.ends_with('…'));
        // This PC's own names are the ones left out.
        let own = own_names();
        if let Ok(pc) = std::env::var("COMPUTERNAME") {
            assert!(own.pc.contains(&pc));
        }
        if let Ok(user) = std::env::var("USERNAME") {
            assert!(own.user.contains(&user));
        }
    }

    /// A failure's details have no path: neither the call's own (the repository, the cache,
    /// an absolute argument) nor any other absolute path, in any of the forms restic writes
    /// them. A relative path goes only when it is given as known, and the calls give only
    /// their absolute arguments.
    #[test] // spec: OPS-076
    fn failed_messages_have_no_path() {
        let repo = Path::new(r"E:\LILITH-Backups\0a1b2c3d");
        let cache = Path::new(r"C:\Users\Fake\AppData\Local\LILITH\cache\restic");
        for (text, expected) in [
            (
                r"Fatal: unable to open config file: Stat: CreateFile E:\LILITH-Backups\0a1b2c3d\config: The system cannot find the path specified.",
                "Fatal: unable to open config file: Stat: CreateFile <path>: The system cannot find the path specified.",
            ),
            (
                r"Fatal: repository does not exist at E:/LILITH-Backups/0a1b2c3d",
                "Fatal: repository does not exist at <path>",
            ),
            (
                r"open D:\My Work\scene 1\a b.png: The process cannot access the file",
                "open <path>: The process cannot access the file",
            ),
            (
                r#"cache "C:\Users\Fake\AppData\Local\LILITH\cache\restic\x" is gone"#,
                r#"cache "<path>" is gone"#,
            ),
            (
                r"lstat \\?\D:\ws\x.txt: denied, and \\server\share\y too",
                "lstat <path>: denied, and <path>",
            ),
            (
                "error for /C/Users/Fake/ws/file.txt: changed",
                "error for <path>: changed",
            ),
            (
                "Fatal: wrong password or no key found",
                "Fatal: wrong password or no key found",
            ),
            (
                "and/or http://example: 3 errors",
                "and/or http://example: 3 errors",
            ),
            // A UNC path with forward slashes.
            (
                "open //server/share/dir/f.txt: access denied",
                "open <path>: access denied",
            ),
            // A path straight after ':', '<', '>' or '{'.
            (r"Stat:C:\Users\Fake\x.txt: gone", "Stat:<path>: gone"),
            (r"lstat<D:\ws\a.txt>: gone", "lstat<<path>>: gone"),
            (r"lstat>D:\ws\a.txt: gone", "lstat><path>: gone"),
            (r"{D:\ws\a.txt: gone", "{<path>: gone"),
            // A path rooted with no drive.
            (r"open \Users\Fake\x.txt: denied", "open <path>: denied"),
            // A file URL, with two slashes or three.
            (
                "open file://C:/Users/Fake/x.txt: denied",
                "open <path>: denied",
            ),
            (
                "open file:///C:/Users/Fake/x.txt: denied",
                "open <path>: denied",
            ),
            // A quoted path ends at its matching closing quote, so a quote inside it stays in.
            (
                r"remove 'C:\Music\Rock 'n' Roll\x.txt': denied",
                "remove '<path>': denied",
            ),
            // An opening quote with no closing one: the path ends at ": " or the line's end.
            (
                r"remove 'C:\Music\Rock 'n' Roll\x.txt: denied",
                "remove '<path>: denied",
            ),
            (r"open 'C:\Music\Rock 'n' Roll\x.txt", "open '<path>"),
            // A quote with more than whitespace after it closes nothing: all of it goes.
            (r#"open "D:\a "b" c\x.txt" failed"#, r#"open "<path>"#),
            (
                r"remove 'C:\Users\Fake\O'Brien.txt: denied",
                "remove '<path>: denied",
            ),
            (
                r"remove 'C:\Music\Rock 'n' Roll.txt: denied",
                "remove '<path>: denied",
            ),
            // An apostrophe inside a quoted path.
            (
                r"remove 'C:\Users\Fake\O'Brien\notes.txt': denied",
                "remove '<path>': denied",
            ),
        ] {
            assert_eq!(without_paths(text, &[repo, cache]), expected, "{text}");
        }
        assert_eq!(
            without_paths(r"read ws\notes.txt failed", &[Path::new(r"ws\notes.txt")]),
            "read <path> failed"
        );
    }

    #[test] // spec: OPS-050
    fn the_password_command_is_quoted_part_by_part() {
        let parts = password_command(
            Path::new(r"C:\Program Files\LILITH\lil.exe"),
            "dst_0123abcd",
        );
        assert_eq!(
            quoted(&parts).unwrap(),
            r#""C:\Program Files\LILITH\lil.exe" "backup" "password-command" "dst_0123abcd""#
        );
        assert_eq!(quoted(&["a\"b".to_string()]), None);
        assert_eq!(quoted(&[]), None);
    }

    /// `init`'s message gives the repository id, and `snapshots`' one-line array its backups
    /// with their times in UTC (restic writes the PC's offset and a fraction); nothing else of
    /// a snapshot (its paths, its host) is read.
    #[test] // spec: OPS-078
    fn init_and_snapshots_are_read() {
        assert_eq!(
            parse_line(r#"{"message_type":"initialized","id":"5f1e00","repository":"X:\\r"}"#),
            Some(Message::Initialized {
                id: "5f1e00".into()
            })
        );
        let line = r#"[{"time":"2026-12-19T11:30:00.1234567+01:00","tree":"t","paths":["X:\\ws"],"hostname":"h","tags":["manual","ws-ab"],"id":"2222bbbb","short_id":"2222bb","summary":{"total_files_processed":8,"total_bytes_processed":800}},{"time":"2026-12-18T10:00:00Z","id":"1111aaaa"}]"#;
        let Some(Message::Snapshots(found)) = parse_line(line) else {
            panic!("not read: {line}");
        };
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].id, "2222bbbb");
        assert_eq!(found[0].tags, ["manual", "ws-ab"]);
        assert_eq!(
            found[0].summary,
            Some(SnapshotSummary {
                total_files_processed: 8,
                total_bytes_processed: 800
            })
        );
        let utc = |s: &Snapshot| s.time_utc().map(lil_schema::time::rfc3339);
        assert_eq!(utc(&found[0]).as_deref(), Some("2026-12-19T10:30:00Z"));
        assert_eq!(utc(&found[1]).as_deref(), Some("2026-12-18T10:00:00Z"));
        assert_eq!((found[1].tags.len(), found[1].summary.clone()), (0, None));
        for odd in [
            "2026-12-19",
            "2026-12-19T11:30:00+0100",
            "2026-12-19T11:30:00.5",
        ] {
            let s = Snapshot {
                time: odd.into(),
                ..Snapshot::default()
            };
            assert_eq!(s.time_utc(), None, "{odd}");
        }
    }
}
