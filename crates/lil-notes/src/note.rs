//! `note.json` v1 (Appendix K): the note, its pointed parts (`picks`), the windows that hold
//! them, the build it came from; the note's id, kind, size and state; and the table of moves
//! between states.

use std::fmt;
use std::io;
use std::path::PathBuf;

use lil_platform::{IdSource as _, RandomIds};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

/// The error code of a save after sending (Appendix K, "The runner").
pub const LOCKED: &str = "notes.locked";

/// The error code of a save, send, reply or move that waited too long for the note's lock
/// (Appendix K, "The runner").
pub const LOCK_TIMEOUT: &str = "notes.lock_timeout";

/// The error code of a second worker on a channel whose worker is running (QA-095).
pub const BUSY: &str = "notes.busy";

/// The error code of a `claude` whose help lacks one of `CLAUDE_ARGS_V1`'s flags or choices, or
/// whose version check fails (P4e-R12).
pub const CLAUDE_UNSUPPORTED: &str = "notes.claude_unsupported";

/// The error code of a run that would start while a checkout file the checks run differs from
/// its blob in the checkout's `HEAD` (Appendix K, "The runner").
pub const CHECKOUT_CHANGED: &str = "notes.checkout_changed";

/// The `type` of the line a run's `run/log.jsonl` gets for each other note the runner put back
/// as it was when the run started (Appendix K, "The runner"); `id` names the note.
pub const NOTE_RESTORED: &str = "notes.note_restored";

/// The `type` of a line of a run's `run/log.jsonl` that `claude` printed as plain text, not as a
/// `stream-json` event; `text` holds it.
pub const LIL_TEXT: &str = "lil_text";

/// The error code of a small note whose build has no source commit to run on (QA-097).
pub const NO_SOURCE: &str = "notes.no_source";

/// What the note model and its store refuse, or fail at.
#[derive(Debug)]
pub enum NoteError {
    /// The note was sent: `note.json` is never written again ([`LOCKED`]).
    Locked(NoteId),
    /// Not `dn_` and 12 lowercase hex characters.
    BadId(String),
    /// No such note in the store.
    NotFound(NoteId),
    /// A move out of `draft` other than [`crate::Store::send`]'s.
    NotSent(NoteId),
    /// Another process held the note's lock for the whole wait ([`LOCK_TIMEOUT`]).
    LockTimeout(NoteId),
    /// A move outside the table of the note's size now (Appendix K, "States").
    Move { size: Size, from: State, to: State },
    /// A move of the table that isn't the owner's, so the app may not make it (Appendix K, "Who
    /// makes each move").
    NotAppMove { size: Size, from: State, to: State },
    /// A move of the table that isn't the worker's, `lil`'s or the orchestrator's own, made as
    /// that mover (Appendix K, "Who makes each move").
    NotTheirMove {
        by: String,
        size: Size,
        from: State,
        to: State,
    },
    /// A mover other than `app`, `lil`, `worker` or `orchestrator`.
    UnknownBy(String),
    /// A `note.json` of another schema than 1.
    Schema(u32),
    /// A file of the note folder could not be read or written.
    Io(PathBuf, io::Error),
    /// A file of the note folder is not the JSON it should be.
    Json(PathBuf, serde_json::Error),
    /// Another worker runs this channel's notes ([`BUSY`]).
    Busy,
    /// `claude` can't run a note ([`CLAUDE_UNSUPPORTED`]), in words.
    ClaudeUnsupported(String),
    /// The note's build has no source commit ([`NO_SOURCE`]).
    NoSource(NoteId),
    /// These checkout files differ from their blobs in the checkout's `HEAD` (the files the
    /// checks run) or from the runner's copies of the last clean run (the git files its git
    /// reads) ([`CHECKOUT_CHANGED`]): no run starts.
    CheckoutChanged {
        /// The changed files.
        files: Vec<String>,
        /// The change to the git files among them, masked (`masked_diff`); empty for the rest.
        diff: String,
    },
    /// A step of a run failed (git, a file of the runner worktree), in words.
    Run(String),
    /// `name` is not a file inside the note's folder (or its `run/`): a path out of it, through
    /// `..`, a drive, a link or anything else, is refused.
    Outside { id: NoteId, name: String },
    /// "Run checks" on a note that isn't a proposed small note (P4e-R13).
    NotProposed {
        id: NoteId,
        size: Size,
        state: State,
    },
    /// "Run checks" while the note's checks run.
    ChecksRunning(NoteId),
}

impl NoteError {
    /// The error code, for the errors that have one: [`LOCKED`], [`LOCK_TIMEOUT`], [`BUSY`],
    /// [`CLAUDE_UNSUPPORTED`], [`NO_SOURCE`] and [`CHECKOUT_CHANGED`].
    pub fn code(&self) -> Option<&'static str> {
        match self {
            NoteError::Locked(_) => Some(LOCKED),
            NoteError::LockTimeout(_) => Some(LOCK_TIMEOUT),
            NoteError::Busy => Some(BUSY),
            NoteError::ClaudeUnsupported(_) => Some(CLAUDE_UNSUPPORTED),
            NoteError::NoSource(_) => Some(NO_SOURCE),
            NoteError::CheckoutChanged { .. } => Some(CHECKOUT_CHANGED),
            _ => None,
        }
    }
}

impl fmt::Display for NoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoteError::Locked(id) => write!(
                f,
                "{LOCKED}: note {id} was sent and can't be changed; add a reply instead"
            ),
            NoteError::BadId(s) => write!(f, "{s:?} is not a note id (dn_ and 12 hex characters)"),
            NoteError::NotFound(id) => write!(f, "there is no note {id}"),
            NoteError::NotSent(id) => write!(
                f,
                "note {id} is a draft: only `send` moves it out of `draft`"
            ),
            NoteError::LockTimeout(id) => write!(
                f,
                "{LOCK_TIMEOUT}: note {id} is held by another program, and waiting for it ran out"
            ),
            NoteError::Move { size, from, to } => {
                write!(f, "a {size} note can't move from `{from}` to `{to}`")
            }
            NoteError::NotAppMove { size, from, to } => write!(
                f,
                "the app can't move a {size} note from `{from}` to `{to}`: that move is the \
                 worker's or the orchestrator's"
            ),
            NoteError::NotTheirMove { by, size, from, to } => write!(
                f,
                "the {by} can't move a {size} note from `{from}` to `{to}`: that move isn't the \
                 {by}'s; nothing was changed"
            ),
            NoteError::UnknownBy(by) => write!(
                f,
                "{by:?} can't move a note: only app, lil, worker or orchestrator"
            ),
            NoteError::Schema(n) => write!(f, "note.json schema {n} is not 1"),
            NoteError::Io(path, e) => write!(f, "{}: {e}", path.display()),
            NoteError::Json(path, e) => write!(f, "{}: {e}", path.display()),
            NoteError::Busy => write!(
                f,
                "{BUSY}: another worker is running this channel's notes; this one stops"
            ),
            NoteError::ClaudeUnsupported(why) => write!(f, "{CLAUDE_UNSUPPORTED}: {why}"),
            NoteError::NoSource(id) => write!(
                f,
                "{NO_SOURCE}: note {id} came from a build with no source commit, so it can't run"
            ),
            NoteError::CheckoutChanged { files, diff } => {
                write!(
                    f,
                    "{CHECKOUT_CHANGED}: {} changed, and the checks run it or the runner's git \
                     reads it, so no note runs until it is restored. A file the checks run, such \
                     as tools/dev-shell.ps1, must be HEAD's: `git checkout -- <file>`, or commit \
                     it. A git file (.git/config, .git/info/attributes, .git/info/exclude, the \
                     runner worktree's config.worktree) must be as it was at the last clean run: \
                     put it back, or, if you changed it yourself, take it as it is with `lil dev \
                     notes accept-checkout-git`. The checkout's hooks folder (its \
                     core.hooksPath) must be HEAD's, with nothing added, changed or ignored, \
                     and with no core.hooksPath, .git/hooks may hold only *.sample files: \
                     restore it. An uncommitted edit of your own refuses runs \
                     too: that is the safe side",
                    files.join(", ")
                )?;
                if !diff.is_empty() {
                    write!(f, "\nThe change, credentials masked:\n{diff}")?;
                }
                Ok(())
            }
            NoteError::Run(why) => f.write_str(why),
            NoteError::Outside { id, name } => {
                write!(f, "{name:?} isn't a file of note {id}")
            }
            NoteError::NotProposed { id, size, state } => write!(
                f,
                "note {id} is a {size} note in `{state}`: checks run only on a proposed small \
                 note, once you have read its change"
            ),
            NoteError::ChecksRunning(id) => {
                write!(f, "the checks of note {id} are running already")
            }
        }
    }
}

impl std::error::Error for NoteError {}

/// A note's id, also its folder's name: `dn_` and 12 lowercase hex characters, so it never
/// clashes with a region note's `n_` (QA-094, P4e-R5).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NoteId(String);

impl NoteId {
    /// A new random id.
    #[allow(clippy::new_without_default)]
    pub fn new() -> NoteId {
        // `dn_` and 16 hex characters from the platform's generator, cut to 12.
        let mut id = RandomIds.id("dn");
        id.truncate(15);
        NoteId(id)
    }

    /// `s` as an id, if it is one.
    pub fn parse(s: &str) -> crate::Result<NoteId> {
        let ok = s.len() == 15
            && s.starts_with("dn_")
            && s[3..]
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if ok {
            Ok(NoteId(s.to_string()))
        } else {
            Err(NoteError::BadId(s.to_string()))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for NoteId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for NoteId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for NoteId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<NoteId, D::Error> {
        let s = String::deserialize(d)?;
        NoteId::parse(&s).map_err(serde::de::Error::custom)
    }
}

/// A note's kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Change,
    Broken,
    Idea,
}

/// A note's size: small notes run at once, big ones go to the orchestrator's queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Size {
    Small,
    Big,
}

impl fmt::Display for Size {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Size::Small => "small",
            Size::Big => "big",
        })
    }
}

/// A note's state, `state.json`'s `state` (Appendix K, "States").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Draft,
    Queued,
    Running,
    WaitingQuota,
    Proposed,
    Approved,
    Landed,
    Rejected,
    Escalated,
    Interrupted,
    Failed,
    Refused,
    Taken,
    WaitingOwner,
    Building,
    InReview,
}

impl State {
    /// Every state.
    pub const ALL: [State; 16] = [
        State::Draft,
        State::Queued,
        State::Running,
        State::WaitingQuota,
        State::Proposed,
        State::Approved,
        State::Landed,
        State::Rejected,
        State::Escalated,
        State::Interrupted,
        State::Failed,
        State::Refused,
        State::Taken,
        State::WaitingOwner,
        State::Building,
        State::InReview,
    ];

    /// The serde name.
    pub fn as_str(self) -> &'static str {
        match self {
            State::Draft => "draft",
            State::Queued => "queued",
            State::Running => "running",
            State::WaitingQuota => "waiting_quota",
            State::Proposed => "proposed",
            State::Approved => "approved",
            State::Landed => "landed",
            State::Rejected => "rejected",
            State::Escalated => "escalated",
            State::Interrupted => "interrupted",
            State::Failed => "failed",
            State::Refused => "refused",
            State::Taken => "taken",
            State::WaitingOwner => "waiting_owner",
            State::Building => "building",
            State::InReview => "in_review",
        }
    }
}

impl fmt::Display for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Appendix K's "States", row by row: a note of `size` (`state.json`'s) may move from any state
/// of the row's first list to any of its second. `landed` and `rejected` start no row. A move
/// into `escalated` follows the small rows; after it the note is big and follows the big rows.
#[rustfmt::skip]
const MOVES: &[(Size, &[State], &[State])] = {
    use Size::{Big, Small};
    use State::*;
    &[
        (Small, &[Draft], &[Queued]),
        (Small, &[Queued], &[Running]),
        (Small, &[Running], &[Proposed, Escalated, Failed, Refused, WaitingQuota, Interrupted]),
        (Small, &[WaitingQuota], &[Running]),
        (Small, &[Proposed], &[Approved, Rejected]),
        (Small, &[Proposed, Failed, Interrupted], &[Queued]),
        (Small, &[Refused], &[Queued]),
        (Small, &[Proposed, Failed, Refused, Interrupted], &[Escalated]),
        (Small, &[Approved], &[Landed]),
        (Small, &[Approved], &[Escalated, Rejected]),
        (Big, &[Draft], &[Queued]),
        (Big, &[Queued, Escalated], &[Taken]),
        // Any later state of the chain taken → waiting_owner → building → in_review → landed.
        (Big, &[Taken], &[WaitingOwner, Building, InReview, Landed]),
        (Big, &[WaitingOwner], &[Building, InReview, Landed]),
        (Big, &[Building], &[InReview, Landed]),
        (Big, &[InReview], &[Landed]),
        (Big, &[InReview], &[Building]),
        (Big, &[Queued, Escalated, Taken, WaitingOwner, Building, InReview], &[Rejected]),
    ]
};

/// Whether a note whose size now is `size` may move from `from` to `to`. Who may make the move
/// is the caller's check (Appendix K, "Who makes each move").
pub fn move_allowed(size: Size, from: State, to: State) -> bool {
    MOVES
        .iter()
        .any(|(s, f, t)| *s == size && f.contains(&from) && t.contains(&to))
}

/// Who makes each move (Appendix K, "Who makes each move"), the one table of movers: the rows
/// of [`MOVES`] each of `app`, `lil`, `worker` and `orchestrator` makes. The app makes the
/// owner's moves ("Send", "Approve", "Reject", "Reply", "Make it big" and "Resend with pictures
/// masked"), `lil note` its own `draft → queued`, the worker the run's moves and `proposed →
/// escalated` when its re-check after "Run checks" refuses (P4e-R13), and the
/// orchestrator (`lil dev notes mark`) the big table's moves but `draft → queued`, and
/// `approved` to `landed`, `escalated` or `rejected`.
#[rustfmt::skip]
const WHO_MOVES: &[(&str, Size, &[State], &[State])] = {
    use Size::{Big, Small};
    use State::*;
    &[
        ("app", Small, &[Draft], &[Queued]),                                     // "Send"
        ("app", Big, &[Draft], &[Queued]),                                       // "Send"
        ("app", Small, &[Proposed], &[Approved, Rejected]),                      // "Approve", "Reject"
        ("app", Small, &[Proposed, Failed, Interrupted], &[Queued]),             // "Reply"
        ("app", Small, &[Refused], &[Queued]),                   // "Resend with pictures masked", "Reply"
        ("app", Small, &[Proposed, Failed, Refused, Interrupted], &[Escalated]), // "Make it big"
        ("lil", Big, &[Draft], &[Queued]),                                       // `lil note`
        ("worker", Small, &[Queued], &[Running]),
        ("worker", Small, &[Running], &[Proposed, Escalated, Failed, Refused, WaitingQuota, Interrupted]),
        ("worker", Small, &[WaitingQuota], &[Running]),
        ("worker", Small, &[Proposed], &[Escalated]),         // its re-check after "Run checks"
        ("orchestrator", Small, &[Approved], &[Landed, Escalated, Rejected]),
        ("orchestrator", Big, &[Queued, Escalated], &[Taken]),
        ("orchestrator", Big, &[Taken], &[WaitingOwner, Building, InReview, Landed]),
        ("orchestrator", Big, &[WaitingOwner], &[Building, InReview, Landed]),
        ("orchestrator", Big, &[Building], &[InReview, Landed]),
        ("orchestrator", Big, &[InReview], &[Landed, Building]),
        ("orchestrator", Big, &[Queued, Escalated, Taken, WaitingOwner, Building, InReview], &[Rejected]),
    ]
};

/// Whether `by` may move a note whose size now is `size` from `from` to `to`: whether the move
/// is in the states table ([`MOVES`]) and is `by`'s ([`WHO_MOVES`]).
pub fn may_move(by: &str, size: Size, from: State, to: State) -> bool {
    move_allowed(size, from, to)
        && WHO_MOVES
            .iter()
            .any(|(b, s, f, t)| *b == by && *s == size && f.contains(&from) && t.contains(&to))
}

/// Whether the app may move a note whose size now is `size` from `from` to `to`: whether it is
/// one of the owner's moves ([`may_move`] as `app`).
pub fn app_may_move(size: Size, from: State, to: State) -> bool {
    may_move("app", size, from, to)
}

/// `{x, y, width, height}` in device pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RectPx {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Where a part is declared (Appendix K, "SourceLoc"); see [`crate::repo_path`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceLoc {
    pub file: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
    pub qml_type: String,
    pub unmapped: bool,
}

/// One pointed part.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pick {
    pub label_path: Vec<String>,
    pub qml_type: String,
    pub object_name: Option<String>,
    pub note_name: Option<String>,
    pub source: Option<SourceLoc>,
    pub chain: Vec<SourceLoc>,
    pub rect: RectPx,
    pub window: u32,
    /// Untrusted (ARCH-060).
    pub visible_text: Option<String>,
    /// Untrusted (ARCH-060).
    pub selected_text: Option<String>,
    pub props: Map<String, Value>,
    pub crop: Option<String>,
}

/// A window that holds a pointed part.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowShot {
    pub file: String,
    pub picture_rects: Vec<RectPx>,
}

/// What happened just before the note.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recent {
    pub events: Vec<Value>,
    pub diagnostics: Vec<Value>,
    /// Today's app log, for `broken` only.
    pub log: Option<Vec<String>>,
}

/// The build the note came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildStamp {
    pub commit: Option<String>,
    pub dirty: bool,
    pub channel: String,
    pub plan_branch: Option<String>,
}

/// `note.json` v1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    /// Always 1.
    pub schema: u32,
    pub id: NoteId,
    pub created_utc: String,
    pub sent_utc: Option<String>,
    pub app: String,
    pub kind: Kind,
    /// As sent; the size now is `state.json`'s.
    pub size: Size,
    pub size_reason: String,
    pub text: String,
    pub picks: Vec<Pick>,
    pub windows: Vec<WindowShot>,
    /// Appendix K's Context: `visible_panels`, `workspace_id`, `selection`, `review_view`,
    /// `filter`, `theme` and `window`.
    pub context: Value,
    pub recent: Recent,
    pub build: BuildStamp,
    pub capture_failed: bool,
}

impl Note {
    /// The schema this crate reads and writes.
    pub const SCHEMA: u32 = 1;

    /// A `note.json`'s bytes as a note, refusing any schema but 1.
    pub fn from_json(bytes: &[u8]) -> Result<Note, NoteError> {
        let note: Note = serde_json::from_slice(bytes)
            .map_err(|e| NoteError::Json(PathBuf::from("note.json"), e))?;
        if note.schema != Note::SCHEMA {
            return Err(NoteError::Schema(note.schema));
        }
        Ok(note)
    }
}

/// A note for tests: one pointed part, nothing captured beyond it.
#[cfg(test)]
pub(crate) fn sample(kind: Kind, size: Size) -> Note {
    Note {
        schema: 1,
        id: NoteId::new(),
        created_utc: "2026-12-14T10:00:00Z".into(),
        sent_utc: None,
        app: "lil-image".into(),
        kind,
        size,
        size_reason: "One pointed part on a change.".into(),
        text: "Make the label bold.".into(),
        picks: Vec::new(),
        windows: Vec::new(),
        context: serde_json::json!({}),
        recent: Recent {
            events: Vec::new(),
            diagnostics: Vec::new(),
            log: None,
        },
        build: BuildStamp {
            commit: Some("25b76c09".into()),
            dirty: false,
            channel: "dev".into(),
            plan_branch: Some("plan-4e".into()),
        },
        capture_failed: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn keys(v: &Value) -> Vec<&str> {
        v.as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect()
    }

    #[test] // spec: QA-094
    fn ids_are_dn_and_twelve_hex() {
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..200 {
            let id = NoteId::new();
            let s = id.as_str();
            assert_eq!(s.len(), 15, "{s}");
            assert!(s.starts_with("dn_"), "{s}");
            assert!(
                s[3..]
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                "{s}"
            );
            assert_eq!(NoteId::parse(s).unwrap(), id);
            assert!(seen.insert(s.to_string()), "an id came twice: {s}");
        }
        for bad in [
            "",
            "dn_",
            "dn_0123456789a",
            "dn_0123456789abc",
            "dn_0123456789AB",
            "dn_0123456789ag",
            "n_0123456789ab",
            "DN_0123456789ab",
            "xdn_0123456789a",
        ] {
            assert!(NoteId::parse(bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test] // spec: QA-093
    fn note_json_round_trips_v1() {
        // Written by hand from Appendix K's tables, not from the structs.
        let text = r#"{
          "schema": 1,
          "id": "dn_0123456789ab",
          "created_utc": "2026-12-14T10:00:00Z",
          "sent_utc": "2026-12-14T10:01:00Z",
          "app": "lil-image",
          "kind": "broken",
          "size": "small",
          "size_reason": "One pointed part on a change.",
          "text": "Make the label bold.",
          "picks": [{
            "label_path": ["Shell", "TopBar", "saveButton"],
            "qml_type": "IconButton",
            "object_name": "saveButton",
            "note_name": null,
            "source": {"file": "apps/lil-ui-kit/qml/shell/TopBar.qml", "line": 42, "column": 9,
                       "qml_type": "IconButton", "unmapped": false},
            "chain": [
              {"file": "apps/lil-ui-kit/qml/shell/TopBar.qml", "line": 42, "column": 9,
               "qml_type": "IconButton", "unmapped": false},
              {"file": "qrc:/qt/qml/Other/Main.qml", "line": null, "column": null,
               "qml_type": "Window", "unmapped": true}
            ],
            "rect": {"x": 10, "y": -4, "width": 120, "height": 32},
            "window": 1,
            "visible_text": "Save",
            "selected_text": null,
            "props": {"enabled": true, "visible": true, "checked": false, "currentIndex": 2,
                      "text": "Save"},
            "crop": "pick-1.png"
          }],
          "windows": [{"file": "window-1.png",
                       "picture_rects": [{"x": 0, "y": 40, "width": 800, "height": 600}]}],
          "context": {"visible_panels": ["browse", "notes"], "workspace_id": null,
                      "selection": null, "review_view": null, "filter": null, "theme": "dark",
                      "window": {"w": 1600, "h": 900, "scale": 1.5}},
          "recent": {"events": [{"kind": "job.done"}], "diagnostics": [], "log": ["a line"]},
          "build": {"commit": "25b76c09", "dirty": false, "channel": "dev",
                    "plan_branch": "plan-4e"},
          "capture_failed": false
        }"#;
        let written: Value = serde_json::from_str(text).unwrap();
        let note: Note = serde_json::from_str(text).unwrap();
        assert_eq!(note.schema, 1);
        assert_eq!(note.id.as_str(), "dn_0123456789ab");
        assert_eq!(note.kind, Kind::Broken);
        assert_eq!(note.size, Size::Small);
        assert_eq!(note.picks[0].rect.y, -4);
        assert!(note.picks[0].chain[1].unmapped);
        assert_eq!(note.picks[0].chain[1].line, None);

        let back = serde_json::to_value(&note).unwrap();
        assert_eq!(back, written);
        assert_eq!(
            keys(&back),
            [
                "schema",
                "id",
                "created_utc",
                "sent_utc",
                "app",
                "kind",
                "size",
                "size_reason",
                "text",
                "picks",
                "windows",
                "context",
                "recent",
                "build",
                "capture_failed"
            ]
        );
        assert_eq!(
            keys(&back["picks"][0]),
            [
                "label_path",
                "qml_type",
                "object_name",
                "note_name",
                "source",
                "chain",
                "rect",
                "window",
                "visible_text",
                "selected_text",
                "props",
                "crop"
            ]
        );
        assert_eq!(
            keys(&back["picks"][0]["source"]),
            ["file", "line", "column", "qml_type", "unmapped"]
        );
        assert_eq!(
            keys(&back["picks"][0]["rect"]),
            ["x", "y", "width", "height"]
        );
        assert_eq!(keys(&back["windows"][0]), ["file", "picture_rects"]);
        assert_eq!(keys(&back["recent"]), ["events", "diagnostics", "log"]);
        assert_eq!(
            keys(&back["build"]),
            ["commit", "dirty", "channel", "plan_branch"]
        );

        // A draft made by `lil note`: no pictures, nulls where nothing is known.
        let draft = Note {
            sent_utc: None,
            app: "lil".into(),
            picks: Vec::new(),
            windows: Vec::new(),
            recent: Recent {
                events: Vec::new(),
                diagnostics: Vec::new(),
                log: None,
            },
            build: BuildStamp {
                commit: None,
                dirty: false,
                channel: "stable".into(),
                plan_branch: None,
            },
            ..note.clone()
        };
        let v = serde_json::to_value(&draft).unwrap();
        assert_eq!(v["sent_utc"], Value::Null);
        assert_eq!(v["recent"]["log"], Value::Null);
        assert_eq!(v["build"]["commit"], Value::Null);
        assert_eq!(v["picks"], json!([]));
        let again: Note = serde_json::from_value(v).unwrap();
        assert_eq!(again, draft);

        // Only schema 1 is read, and only a well-formed id.
        let mut other = written.clone();
        other["schema"] = json!(2);
        assert!(Note::from_json(&serde_json::to_vec(&other).unwrap()).is_err());
        let mut bad_id = written.clone();
        bad_id["id"] = json!("n_0123456789ab");
        assert!(serde_json::from_value::<Note>(bad_id).is_err());
        let mut bad_state = written;
        bad_state["kind"] = json!("bug");
        assert!(serde_json::from_value::<Note>(bad_state).is_err());
    }
}
