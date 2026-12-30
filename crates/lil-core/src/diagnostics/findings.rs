//! Findings, their occurrences and their states (QA-113, QA-114; PDF-R7; Appendix M "A
//! finding", "An occurrence", "The `diagnostics` topic").
//!
//! - **A finding** is one problem at one place: its code and its [`Place`]. Its id is `F-` and
//!   the first 6 hex digits of the SHA-256 of the code, a line feed and the place
//!   ([`finding_id`]); the store's key is the whole hash ([`finding_key`]). Two findings whose
//!   short ids collide keep the same short id: a tool given that id acts on both.
//! - **A repeat is an occurrence, never a finding.** Every report of a finding counts in its
//!   `occurrences`. The repeats within [`OCCURRENCE_WINDOW`] of the row they fall in (by the
//!   clock's monotonic time) are that one occurrence row, which counts them (`repeats`), so a
//!   fault that repeats a thousand times a second fills neither the store nor the panel; one
//!   whose data names another project or asset has a row of its own, so each is named, up to
//!   [`MAX_OPEN_ROWS`] at once (a further name counts in the latest row). Each
//!   occurrence row publishes one `failure` event; a repeat publishes none. The message and data
//!   of a row are those of its first report, redacted as a bundle's entries are and their
//!   paths cut, but for
//!   `data.limited` (an app report's held-back count, Appendix M "App reports"): a repeat's adds
//!   to its row's, a missing one counting 0, so no count is lost. Its `span` is the span that
//!   report ran in (QA-107), which its `failure` event carries too.
//! - **States.** A finding is `new` until it is seen (`diagnostics.seen`), then `ongoing`. One
//!   that occurs after it was closed (`verified_fixed` or `dismissed`), or while it carries a
//!   claim of a fix (`verifying`, QA-114, or snoozed since: a snooze keeps the claim), `came_back`, with `came_back_after` the claim's fix and build; seen, it is `ongoing` too (`came_back_after` stays, as history). `snoozed` lasts
//!   until the time picked, then it is `ongoing` (`verifying` when it carries a claim): Diagnostics' snooze timer ends it then
//!   ([`Findings::next_wake`]), and a read or a report that comes first ends it too; it is
//!   counted while snoozed. `dismissed` is yours. Each change publishes one `finding_changed`, the finding's
//!   first (to `new`, `was` null) included.
//! - **The fix lifecycle** (QA-114). A claim of its fix (`claim`: `{by, fix?, fix_run?, build?,
//!   at, good_runs?}`) makes an open finding `verifying` ([`Findings::claim`]): by a fix button
//!   that changed something (`button`, with the fix and its run), by you ("Mark as fixed", `you`) or by a
//!   build whose commits say `Fixes: F-<id>`, when no occurrence happened under a build that
//!   already held that commit (`build`, with the build; [`Findings::claim_build`]).
//!   Its detector or check passing again makes an open finding `verified_fixed`, with or without
//!   a claim ([`Findings::pass`]), and sets `verified_fixed_at`; a claim it carries stays, so a
//!   later occurrence says what it came back after. A finding no detector or check can test is
//!   verified by good runs of the operation that failed, counted only while it carries a
//!   claim, and for a build's claim only in a build whose commits name the finding
//!   ([`Findings::good_run`]). A finding keeps the
//!   keys of the operations that met it in its current episode (`events::Op::key`: an
//!   operation id and a hash of its whole subject, within its workspace), the first
//!   [`MAX_KEYS`] of them, and a claim holds every key it keeps; a good run counts only for a
//!   key the claim holds, and the finding is verified once each has [`GOOD_RUNS`] (an
//!   operation that runs once for good passes settled: its one run counts as all of them). So
//!   a run of another operation, or of the same operation on another subject, that reports the
//!   same code at the same place never counts, except a `core.bug`'s: that is a fault in the
//!   operation's own code, so its run counts whatever the subject, and the claim says
//!   `failed_ran` once a subject that failed was among them; a claim on a finding met by more than
//!   [`MAX_KEYS`] keys verifies on the keys kept. The keys clear when the finding is verified
//!   fixed or dismissed, so a later episode counts only its own. The keys and their counts are
//!   internal (the store's `finding_keys`, so they count across core starts; never shown);
//!   the claim shows `good_runs`, the fewest any key has. An occurrence while it carries a
//!   claim makes it `came_back` after that fix or build, its key joining the finding's, so the
//!   next claim holds it too. The three codes an app reports with no operation have no pass: a
//!   finished session of the app that ran what failed is their good run
//!   ([`Findings::app_session`]). Nothing is verified by time alone. Undoing the fix run that
//!   claimed it takes the claim back, whatever its state ([`Findings::withdraw`]).
//! - **The list** (`diagnostics.findings`) holds the findings not yet aged out (every open one,
//!   and a closed one whose last occurrence is within the store's 90 days, or that was verified
//!   fixed within the 14 days its evidence stays), those that need you
//!   first, then by code and place. It is cut at [`MAX_LISTED`], which keeps its answer far
//!   under the line cap (a finding is well under 1 KB): those that need you, then the open,
//!   then the newest are kept, and the answer says how many were left out.
//! - **Inhibition** (QA-115; Appendix M "Notifications"): an open finding whose code needs you
//!   and lists another code in `causes` (`codes_meta`) is the cause of the open findings of that
//!   code: of each, the one at its own place, else the one that happened first. A caused
//!   finding names its cause (`caused_by`) and the cause lists it (`causes`), only while both
//!   are open; it is held back from notifying ([`Findings::toast_due`]) and doesn't count apart
//!   among those that need you ([`Findings::needs_you`]), so one problem counts once. When the
//!   cause closes, the findings it held back may notify ([`Findings::release`]). A volume about
//!   to fill causes nothing unless it holds the workspace or the local data
//!   ([`Findings::volumes`]).
//! - **Not checked any more** (QA-113, QA-116): an open finding at a place the suite doesn't look
//!   at now (`not_checked`): `disk.filling` at a volume that holds none of the folders
//!   `disk_filling` reads ([`Findings::volumes`]), or one of [`AT_A_WORKSPACE`] at a workspace that
//!   is neither open nor the default ([`Findings::workspaces`]), or `check.backup.drive` of a
//!   backup drive that isn't listed ([`Findings::backup_drives`]). It is worked out at each read,
//!   never stored, and only from what is known: a place that can't be told is looked at. It keeps
//!   its state, but causes nothing, doesn't count among those that need you and doesn't notify,
//!   until the suite looks there again.
//!
//! [`Findings`] holds every finding in memory, loaded from the store at start; each change is
//! written whole to the store, so the store's rows follow the memory's.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::Duration;

use lil_protocol::{CodeSpec, codes, codes_meta};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};

use super::place::Place;
use super::recent::{MAX_MESSAGE_CHARS, cut_message};
use super::store::{
    FindingRow, KEEP_FOR, KeyRow, KeyRunsRow, OccurrenceRow, PINNED_AFTER_FIX, RepeatsRow, Row,
};
use crate::telemetry::{format_ts, parse_ts};

/// The repeats of one finding within this time are one occurrence row (Appendix M "Values").
pub const OCCURRENCE_WINDOW: Duration = Duration::from_millis(100);

/// The most occurrence rows of one finding open at once, one for each project or asset named
/// (Appendix M "Values"): a fault that names thousands of assets doesn't fill the store.
pub const MAX_OPEN_ROWS: usize = 16;
/// The most findings `diagnostics.findings` lists (module docs).
pub const MAX_LISTED: usize = 1000;
/// The most occurrence rows `diagnostics.finding` shows: the newest.
pub const MAX_SHOWN_OCCURRENCES: usize = 100;
/// The good runs that verify a claimed finding no detector or check can test (Appendix M
/// "Values").
pub const GOOD_RUNS: u64 = 5;
/// The most operation keys a finding keeps in an episode (Appendix M "Values"): a claim on
/// one met by more verifies on these.
pub const MAX_KEYS: usize = 256;

/// The codes at a workspace that only an open workspace, or a check of the default one, looks at
/// again (module docs, "Not checked any more"). The others at a workspace's place are one-off
/// events, or a fault of the core's own code wherever it runs.
const AT_A_WORKSPACE: [&CodeSpec; 9] = [
    &codes::GIT_LOCK_STALE,
    &codes::INBOX_WATCH_FAILED,
    &codes::INDEX_UNAVAILABLE,
    &codes::INTEGRITY_MISMATCH,
    &codes::MANIFEST_NEEDS_REPAIR,
    &codes::STORE_ORPHAN,
    &codes::WATCH_LOST,
    &codes::WATCH_RESCAN_FAILED,
    &codes::WORKSPACE_READ_ONLY,
];

/// The whole SHA-256, in lower-case hex, of `code`, a line feed and `place`: the store's key.
pub fn finding_key(code: &str, place: &Place) -> String {
    key_of(code, &place.to_string())
}

/// [`finding_key`] of a place as text.
fn key_of(code: &str, place: &str) -> String {
    let digest = Sha256::digest(format!("{code}\n{place}").as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// `F-` and the first 6 hex digits of [`finding_key`].
pub fn finding_id(code: &str, place: &Place) -> String {
    short_id(&finding_key(code, place))
}

fn short_id(key: &str) -> String {
    format!("F-{}", &key[..6])
}

/// A finding's state (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum State {
    New,
    Ongoing,
    CameBack,
    Snoozed,
    Verifying,
    VerifiedFixed,
    Dismissed,
}

impl State {
    const ALL: [State; 7] = [
        State::New,
        State::Ongoing,
        State::CameBack,
        State::Snoozed,
        State::Verifying,
        State::VerifiedFixed,
        State::Dismissed,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            State::New => "new",
            State::Ongoing => "ongoing",
            State::CameBack => "came_back",
            State::Snoozed => "snoozed",
            State::Verifying => "verifying",
            State::VerifiedFixed => "verified_fixed",
            State::Dismissed => "dismissed",
        }
    }

    fn parse(s: &str) -> Option<State> {
        State::ALL.into_iter().find(|st| st.as_str() == s)
    }

    /// Open until it is `verified_fixed` or `dismissed` (Appendix M).
    pub const fn is_open(self) -> bool {
        !matches!(self, State::VerifiedFixed | State::Dismissed)
    }
}

/// A finding, as `diagnostics.findings` lists it (Appendix M "A finding"). Times are RFC 3339
/// UTC. `known_issue` is filled as it is listed ([`super::known`]).
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Finding {
    /// `F-` and 6 lower-case hex digits.
    pub id: String,
    pub code: String,
    pub place: String,
    pub state: State,
    /// Its code's `needs_you`.
    pub needs_you: bool,
    /// Open, at a drive or a workspace LILITH doesn't look at any more, or about a backup drive
    /// that was removed (module docs); left out when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_checked: bool,
    pub first_at: String,
    pub last_at: String,
    /// How many times it happened, repeats included.
    pub occurrences: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snoozed_until: Option<String>,
    /// `{by, fix?, build?, at}`: who claimed its fix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<Value>,
    /// `{fix?, build?}`: the fix or build it came back after.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub came_back_after: Option<Value>,
    /// The id of the open finding that caused it, while both are open (module docs,
    /// "Inhibition").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caused_by: Option<String>,
    /// The ids of the open findings it caused, while it is open.
    pub causes: Vec<String>,
    /// The code whose explanation page it links to.
    pub explanation: String,
}

/// One occurrence row of a finding (Appendix M "An occurrence"), as `diagnostics.finding`
/// shows it; its message cut at [`MAX_MESSAGE_CHARS`].
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Occurrence {
    /// The finding's id.
    pub finding: String,
    pub at: String,
    /// Which of the finding's occurrences, counted from 1, the row's first is.
    pub seq: u64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_record: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<String>,
    /// How many times it happened in the row's time.
    pub repeats: u64,
}

/// `diagnostics.findings`' answer (Appendix M "Tools").
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Listed {
    pub findings: Vec<Finding>,
    /// How many findings past [`MAX_LISTED`] were left out; none when not there.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub left_out: u64,
}

/// `diagnostics.finding`'s answer: the finding and its newest [`MAX_SHOWN_OCCURRENCES`]
/// occurrence rows, oldest first, its fix runs and what changed since the last run that worked
/// ([`super::envrecord::WhatChanged`]).
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Detail {
    pub finding: Finding,
    pub occurrences: Vec<Occurrence>,
    /// How many older occurrence rows were left out; none when not there.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub left_out: u64,
    /// Its fix runs, oldest first; none when not there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fix_runs: Vec<super::fixes::FixRun>,
    /// What changed since the last run that worked (QA-110).
    pub what_changed: super::envrecord::WhatChanged,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
pub(crate) fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl Occurrence {
    pub(crate) fn of(row: OccurrenceRow) -> Occurrence {
        Occurrence {
            finding: short_id(&row.finding),
            at: format_ts(row.at_ms),
            seq: row.seq,
            message: cut_message(&row.message, MAX_MESSAGE_CHARS),
            data: row.data.and_then(|d| serde_json::from_str(&d).ok()),
            env_record: row.env_record,
            span: row.span,
            repeats: row.repeats,
        }
    }
}

/// What a new occurrence row keeps: the report's message and data, redacted, the span it was
/// made in, the hash of the environment record it happened under and the id of the run it
/// happened in.
pub(crate) struct Kept {
    pub message: String,
    pub data: Option<String>,
    pub span: Option<String>,
    pub env_record: Option<String>,
    pub run: Option<i64>,
}

/// The rows to write and the events to publish for a change, in order, the claims it
/// changed, and the findings that may notify.
#[derive(Debug, Default)]
pub(crate) struct Effects {
    pub rows: Vec<Row>,
    pub events: Vec<Value>,
    /// The store keys of the findings whose code needs you that became `new` or `came_back`,
    /// in order: each may notify (Diagnostics' notifications); and of those that closed: its
    /// notification goes.
    pub toasts: Vec<String>,
    /// The codes whose findings a finding that closed caused, or that `looks_changed` names: each
    /// of their open findings may notify now ([`Findings::release`]).
    pub released: Vec<&'static str>,
    /// Each finding written, as its code, a line feed and its place, with the operation keys
    /// its claim counts good runs for: `None` unless it is open and carries a claim.
    pub claims: Vec<(String, Option<HashSet<String>>)>,
}

/// A claimed finding's entry: its `code`, a line feed and its `place`.
pub(crate) fn claimed_entry(code: &str, place: &str) -> String {
    format!("{code}\n{place}")
}

/// Why a change was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// No finding has this id.
    Unknown(String),
    /// The finding is closed: only an open one can be snoozed or claimed.
    Closed(String),
    /// A snooze's end (Unix ms) that is not in the future.
    NotFuture(i64),
}

/// The project and the asset a report's data names.
type Named = [Option<String>; 2];

/// What the report's `data` names ([`Named`]).
pub(super) fn named(data: &Value) -> Named {
    ["project", "asset_id"].map(|key| data[key].as_str().map(str::to_string))
}

/// An occurrence row a finding's repeats fall in.
#[derive(Debug, Clone)]
struct Window {
    /// What its first report named: a repeat that names another project or asset is no repeat.
    named: Named,
    /// When it opened, by the clock's monotonic time.
    opened: Duration,
    at_ms: i64,
    seq: u64,
    repeats: u64,
    /// The row's data as stored.
    data: Option<String>,
}

impl Window {
    fn open_at(&self, now: Duration) -> bool {
        now.saturating_sub(self.opened) < OCCURRENCE_WINDOW
    }
}

/// One finding in memory.
#[derive(Debug, Clone)]
struct Entry {
    key: String,
    id: String,
    code: String,
    place: String,
    state: State,
    first_at_ms: i64,
    last_at_ms: i64,
    occurrences: u64,
    verified_fixed_at_ms: Option<i64>,
    dismissed_at_ms: Option<i64>,
    snoozed_until_ms: Option<i64>,
    claim: Option<Value>,
    came_back_after: Option<Value>,
    /// The rows still open, the oldest first: one for each project or asset named.
    windows: Vec<Window>,
    /// The operation keys that met it in its current episode, at most [`MAX_KEYS`] (module
    /// docs).
    keys: BTreeSet<String>,
    /// The ids of the operations that ever met it, at most [`MAX_KEYS`]: kept when its keys
    /// clear, so the bundle still tells an Inbox output after it is verified fixed.
    ops: BTreeSet<String>,
    /// While it carries a claim and is open, the good runs since the claim of each key the
    /// claim holds.
    runs: BTreeMap<String, u64>,
    /// Its notification for its current change into `new` or `came_back` is settled (posted,
    /// refused by the notifier, or in a summary): no other is due until it changes again. Kept
    /// in the store (`notified`), so one still held back when the core exits is due after a
    /// restart, and one settled isn't.
    toasted: bool,
}

impl Entry {
    /// The finding of `row`, with `keys`, its rows of the store's `finding_keys`: of a closed
    /// finding none counts, and of an open one only those met after it was last verified fixed
    /// (module docs).
    fn load(row: FindingRow, keys: Vec<KeyRow>) -> Entry {
        let json = |s: Option<String>| s.and_then(|s| serde_json::from_str(&s).ok());
        // Only this module writes the state: a row it can't read is still an open finding.
        let state = State::parse(&row.state).unwrap_or(State::Ongoing);
        let claim: Option<Value> = json(row.claim);
        let keys: Vec<KeyRow> = keys
            .into_iter()
            .filter(|k| {
                state.is_open() && row.verified_fixed_at_ms.is_none_or(|at| k.last_at_ms > at)
            })
            .take(MAX_KEYS)
            .collect();
        let runs = if claim.is_some() && state.is_open() {
            keys.iter()
                .map(|k| (k.op_key.clone(), k.runs.unwrap_or(0)))
                .collect()
        } else {
            BTreeMap::new()
        };
        Entry {
            state,
            key: row.key,
            id: row.id,
            code: row.code,
            place: row.place,
            first_at_ms: row.first_at_ms,
            last_at_ms: row.last_at_ms,
            occurrences: row.occurrences,
            verified_fixed_at_ms: row.verified_fixed_at_ms,
            dismissed_at_ms: row.dismissed_at_ms,
            snoozed_until_ms: row.snoozed_until_ms,
            claim,
            came_back_after: json(row.came_back_after),
            windows: Vec::new(),
            ops: row
                .ops
                .and_then(|s| serde_json::from_str::<BTreeSet<String>>(&s).ok())
                .unwrap_or_default(),
            keys: keys.into_iter().map(|k| k.op_key).collect(),
            runs,
            toasted: row.notified,
        }
    }

    /// Writes it whole, and tells Diagnostics' claimed findings what its claim holds now.
    fn write(&self, fx: &mut Effects) {
        fx.rows.push(self.row());
        fx.claims
            .push((claimed_entry(&self.code, &self.place), self.claimed_keys()));
    }

    /// The operation keys its claim counts good runs for, when it is open and carries a claim.
    fn claimed_keys(&self) -> Option<HashSet<String>> {
        (self.claim.is_some() && self.state.is_open()).then(|| self.runs.keys().cloned().collect())
    }

    /// Its keys go: it was verified fixed or dismissed, so its next episode counts only its
    /// own (module docs).
    fn clear_keys(&mut self, fx: &mut Effects) {
        if !self.keys.is_empty() || !self.runs.is_empty() {
            self.keys.clear();
            self.runs.clear();
            fx.rows.push(Row::KeysCleared(self.key.clone()));
        }
    }

    /// `op_key` met it at `now_ms`: a key it doesn't keep yet joins its keys, while it keeps
    /// fewer than [`MAX_KEYS`].
    /// Its operation's id joins its `ops` (the caller writes it).
    fn met_by(&mut self, op_key: &str, now_ms: i64, fx: &mut Effects) {
        let op = op_key.rsplit_once(':').map_or(op_key, |(op, _)| op);
        if self.ops.len() < MAX_KEYS && !self.ops.contains(op) {
            self.ops.insert(op.to_string());
        }
        if self.keys.len() < MAX_KEYS && !self.keys.contains(op_key) {
            self.keys.insert(op_key.to_string());
            fx.rows.push(Row::Key(KeyRow {
                finding: self.key.clone(),
                op_key: op_key.to_string(),
                last_at_ms: now_ms,
                runs: None,
            }));
        }
    }

    fn row(&self) -> Row {
        Row::Finding(FindingRow {
            key: self.key.clone(),
            id: self.id.clone(),
            code: self.code.clone(),
            place: self.place.clone(),
            state: self.state.as_str().to_string(),
            first_at_ms: self.first_at_ms,
            last_at_ms: self.last_at_ms,
            occurrences: self.occurrences,
            verified_fixed_at_ms: self.verified_fixed_at_ms,
            snoozed_until_ms: self.snoozed_until_ms,
            claim: self.claim.as_ref().map(Value::to_string),
            came_back_after: self.came_back_after.as_ref().map(Value::to_string),
            ops: (!self.ops.is_empty()).then(|| json!(self.ops).to_string()),
            dismissed_at_ms: self.dismissed_at_ms,
            notified: self.toasted,
        })
    }

    fn needs_you(&self) -> bool {
        codes_meta::meta(&self.code).is_some_and(|m| m.needs_you)
    }

    fn view(&self) -> Finding {
        Finding {
            id: self.id.clone(),
            code: self.code.clone(),
            place: self.place.clone(),
            state: self.state,
            needs_you: self.needs_you(),
            not_checked: false,
            first_at: format_ts(self.first_at_ms),
            last_at: format_ts(self.last_at_ms),
            occurrences: self.occurrences,
            snoozed_until: self.snoozed_until_ms.map(format_ts),
            claim: self.claim.clone(),
            came_back_after: self.came_back_after.clone(),
            caused_by: None,
            causes: Vec::new(),
            explanation: self.code.clone(),
        }
    }

    /// Moves it to `state`, with its `finding_changed` event; nothing if it is there already.
    fn set(&mut self, state: State, fx: &mut Effects) -> bool {
        if self.state == state {
            return false;
        }
        let was = self.state;
        self.state = state;
        if state != State::Snoozed {
            self.snoozed_until_ms = None;
        }
        fx.events.push(changed(&self.id, state, Some(was)));
        self.toasted = false;
        self.may_notify(fx);
        if was.is_open() && !state.is_open() {
            if self.needs_you() {
                fx.toasts.push(self.key.clone());
            }
            fx.released
                .extend(codes_meta::meta(&self.code).map_or(&[][..], |m| m.causes));
        }
        true
    }

    /// It became `state` (its `toasted` cleared), or a cause that held it back closed: when it
    /// is `new` or `came_back` and its code needs you, it may notify.
    fn may_notify(&self, fx: &mut Effects) {
        if matches!(self.state, State::New | State::CameBack) && self.needs_you() {
            fx.toasts.push(self.key.clone());
        }
    }

    /// Whether an occurrence now makes it `came_back`: it is closed, or carries a claim
    /// (`verifying`, or snoozed since; QA-114).
    fn comes_back(&self) -> bool {
        self.claim.is_some()
            || matches!(
                self.state,
                State::Verifying | State::VerifiedFixed | State::Dismissed
            )
    }

    /// Whether an occurrence at `now` (monotonic) that named `named` opens an occurrence row,
    /// rather than counting in an open one ([`Entry::open_row`]), whatever operation met it.
    fn opens_row(&self, now: Duration, named: &Named) -> bool {
        self.comes_back() || self.open_row(now, named).is_none()
    }

    /// The row open at `now` a repeat that named `named` counts in: that of the same project
    /// and asset, or the latest when it named none or [`MAX_OPEN_ROWS`] are open.
    fn open_row(&self, now: Duration, named: &Named) -> Option<usize> {
        let open = |w: &Window| w.open_at(now);
        let same = self
            .windows
            .iter()
            .rposition(|w| open(w) && w.named == *named);
        same.or_else(|| {
            let full = self.windows.iter().filter(|w| open(w)).count() >= MAX_OPEN_ROWS;
            (full || named.iter().all(Option::is_none))
                .then(|| self.windows.iter().rposition(open))
                .flatten()
        })
    }

    /// A snooze whose time has come ends: it is `ongoing`, or `verifying` when it carries a
    /// claim (QA-114).
    fn wake(&mut self, now_ms: i64, fx: &mut Effects) -> bool {
        let due = self.state == State::Snoozed && self.snoozed_until_ms.is_none_or(|u| now_ms >= u);
        let to = if self.claim.is_some() {
            State::Verifying
        } else {
            State::Ongoing
        };
        due && self.set(to, fx)
    }

    /// It carries `claim` now and is `verifying` (module docs): the claim holds every
    /// operation key it keeps, none with a good run yet.
    fn claimed(&mut self, claim: Value, fx: &mut Effects) {
        self.claim = Some(claim);
        self.runs = self.keys.iter().map(|k| (k.clone(), 0)).collect();
        if !self.runs.is_empty() {
            fx.rows.push(Row::KeyRuns(KeyRunsRow {
                finding: self.key.clone(),
                op_key: None,
                runs: 0,
            }));
        }
        self.set(State::Verifying, fx);
        self.write(fx);
    }

    /// Its claim is taken back or gone.
    fn unclaimed(&mut self) -> Option<Value> {
        self.runs.clear();
        self.claim.take()
    }

    /// It is `verified_fixed` as of `now_ms`, its keys cleared.
    fn verified(&mut self, now_ms: i64, fx: &mut Effects) {
        self.set(State::VerifiedFixed, fx);
        self.verified_fixed_at_ms = Some(now_ms);
        self.windows.clear();
        self.clear_keys(fx);
    }
}

/// Adds a repeat's `limited` to its row's `data` (module docs); whether `data` changed. Data
/// that isn't an object (it always is) stays as it is.
fn add_limited(data: &mut Option<String>, limited: u64) -> bool {
    if limited == 0 {
        return false;
    }
    let mut row = match data.as_deref().map(serde_json::from_str::<Value>) {
        None => Map::new(),
        Some(Ok(Value::Object(row))) => row,
        Some(_) => return false,
    };
    let was = row.get("limited").and_then(Value::as_u64).unwrap_or(0);
    row.insert("limited".into(), Value::from(was.saturating_add(limited)));
    *data = Some(Value::Object(row).to_string());
    true
}

/// A `finding_changed` event.
fn changed(id: &str, state: State, was: Option<State>) -> Value {
    json!({
        "kind": "finding_changed",
        "finding": id,
        "state": state.as_str(),
        "was": was.map(State::as_str),
    })
}

/// Where the suite looks for `code` changed: what its findings held back may notify, and so may
/// its own that never did.
fn looks_changed(code: &CodeSpec, fx: &mut Effects) {
    fx.released.push(code.code);
    fx.released
        .extend(codes_meta::meta(code.code).map_or(&[][..], |m| m.causes));
}

/// Every finding, in memory (module docs).
#[derive(Debug, Default)]
pub(crate) struct Findings {
    by_key: HashMap<String, Entry>,
    /// The finding ids this build's commits name (`Fixes:`), which a build's claim needs for a
    /// good run to count.
    pub fixed_here: HashSet<String>,
    /// The places of the volumes the suite writes its records to ([`Findings::volumes`]); `None`
    /// until `disk_filling` has read them.
    written: Option<BTreeSet<String>>,
    /// The places of the volumes `disk_filling` looks at ([`Findings::volumes`]); `None` while
    /// they can't be told.
    volumes: Option<BTreeSet<String>>,
    /// The ids of the workspaces the core looks at ([`Findings::workspaces`]); `None` while they
    /// can't be told.
    workspaces: Option<BTreeSet<String>>,
    /// The ids of the listed backup drives' checks ([`Findings::backup_drives`]); `None` while they
    /// can't be told.
    drives: Option<BTreeSet<String>>,
    /// An open finding became not checked any more, or is checked again, since this was last
    /// taken ([`Findings::take_moved`]).
    moved: bool,
}

impl Findings {
    /// The findings the store holds, with `op_keys`, the rows of its `finding_keys`.
    pub fn load(rows: Vec<FindingRow>, op_keys: Vec<KeyRow>) -> Findings {
        let mut keys: HashMap<String, Vec<KeyRow>> = HashMap::new();
        for key in op_keys {
            keys.entry(key.finding.clone()).or_default().push(key);
        }
        Findings {
            by_key: rows
                .into_iter()
                .map(|row| {
                    let its = keys.remove(&row.key).unwrap_or_default();
                    (row.key.clone(), Entry::load(row, its))
                })
                .collect(),
            fixed_here: HashSet::new(),
            written: None,
            volumes: None,
            workspaces: None,
            drives: None,
            moved: false,
        }
    }

    /// Each open finding that carries a claim, as its code, a line feed and its place, with
    /// the operation keys its claim counts good runs for (Diagnostics' claimed findings).
    pub fn claimed(&self) -> HashMap<String, HashSet<String>> {
        self.by_key
            .values()
            .filter_map(|e| Some((claimed_entry(&e.code, &e.place), e.claimed_keys()?)))
            .collect()
    }

    /// One occurrence of `code` at `place`, met by the operation of key `op_key` (none for a
    /// report made without one), at `now_ms` (Unix ms) and `now` (the clock's monotonic
    /// time). `keep` gives the message and data, and is called only when the occurrence opens
    /// a row; `named` is what its data names ([`named`]) and `limited` its `data.limited` (0
    /// for none), which a repeat adds to its row's (module docs). A repeat
    /// counts in its row whatever its key; the key joins the finding's.
    #[expect(clippy::too_many_arguments, reason = "one occurrence's parts")]
    pub fn occur(
        &mut self,
        code: &str,
        place: &Place,
        op_key: Option<&str>,
        now_ms: i64,
        now: Duration,
        keep: impl FnOnce() -> Kept,
        named: &Named,
        limited: u64,
        fx: &mut Effects,
    ) {
        let key = finding_key(code, place);
        let mut opened = false;
        let entry = self.by_key.entry(key.clone()).or_insert_with(|| {
            fx.events.push(changed(&short_id(&key), State::New, None));
            opened = true;
            Entry {
                id: short_id(&key),
                key,
                code: code.to_string(),
                place: place.to_string(),
                state: State::New,
                first_at_ms: now_ms,
                last_at_ms: now_ms,
                occurrences: 0,
                verified_fixed_at_ms: None,
                dismissed_at_ms: None,
                snoozed_until_ms: None,
                claim: None,
                came_back_after: None,
                windows: Vec::new(),
                keys: BTreeSet::new(),
                ops: BTreeSet::new(),
                runs: BTreeMap::new(),
                toasted: false,
            }
        });
        if opened {
            entry.may_notify(fx);
        }
        entry.wake(now_ms, fx);
        if entry.comes_back() {
            entry.came_back_after = entry.unclaimed().map(|claim| {
                let after: Map<String, Value> = ["fix", "build"]
                    .into_iter()
                    .filter_map(|k| Some((k.to_string(), claim.get(k)?.clone())))
                    .collect();
                Value::Object(after)
            });
            entry.verified_fixed_at_ms = None;
            entry.dismissed_at_ms = None;
            entry.windows.clear();
            entry.set(State::CameBack, fx);
        }
        entry.occurrences += 1;
        // As the wall clock says, also when it was set back: an occurrence under a clock that
        // stood ahead doesn't hold the time there.
        entry.last_at_ms = now_ms;
        if let Some(key) = op_key {
            entry.met_by(key, now_ms, fx);
        }
        match entry.open_row(now, named) {
            Some(i) => {
                let w = &mut entry.windows[i];
                w.repeats += 1;
                let data = add_limited(&mut w.data, limited)
                    .then(|| w.data.clone())
                    .flatten();
                fx.rows.push(Row::Repeats(RepeatsRow {
                    finding: entry.key.clone(),
                    at_ms: w.at_ms,
                    seq: w.seq,
                    repeats: w.repeats,
                    data,
                }));
            }
            None => {
                let kept = keep();
                let seq = entry.occurrences;
                fx.events.push(json!({
                    "kind": "failure",
                    "code": entry.code,
                    "place": entry.place,
                    "finding": entry.id,
                    "message": cut_message(&kept.message, MAX_MESSAGE_CHARS),
                }));
                fx.rows.push(Row::Occurrence(OccurrenceRow {
                    finding: entry.key.clone(),
                    at_ms: now_ms,
                    seq,
                    message: kept.message,
                    data: kept.data.clone(),
                    env_record: kept.env_record,
                    span: kept.span,
                    repeats: 1,
                    run: kept.run,
                }));
                entry.windows.retain(|w| w.open_at(now));
                entry.windows.push(Window {
                    named: named.clone(),
                    opened: now,
                    at_ms: now_ms,
                    seq,
                    repeats: 1,
                    data: kept.data,
                });
            }
        }
        entry.write(fx);
    }

    /// Whether an occurrence of `code` at `place` at `now` (monotonic) that named `named` would
    /// open an occurrence row, so its message and data are to be kept (module docs).
    pub fn opens_row(&self, code: &str, place: &Place, now: Duration, named: &Named) -> bool {
        self.by_key
            .get(&finding_key(code, place))
            .is_none_or(|e| e.opens_row(now, named))
    }

    /// The detector or check of `code` at `place` passed at `now_ms` (Unix ms): its open
    /// finding becomes `verified_fixed` (QA-114, module docs). `None`, with nothing changed,
    /// when it has no finding there or its finding is closed.
    ///
    /// It verifies at once, with or without a claim. The checks and detectors call it, and so
    /// does the route's `passed` for the codes of [`super::VERIFIED_AT_ONCE`] (an alert's
    /// clear); the route sends any other code's pass to [`Findings::good_run`] instead.
    pub fn pass(
        &mut self,
        code: &str,
        place: &Place,
        now_ms: i64,
        fx: &mut Effects,
    ) -> Option<Finding> {
        self.pass_key(&finding_key(code, place), now_ms, fx)
    }

    /// [`Findings::pass`] of the finding of `code` at `place` by a pass that tested again only
    /// part of what its occurrences named: nothing changes, `None`, when a key its episode met
    /// is in `untested` (a diagnostics bundle's logs it didn't read).
    pub fn pass_tested(
        &mut self,
        code: &str,
        place: &Place,
        untested: &HashSet<String>,
        now_ms: i64,
        fx: &mut Effects,
    ) -> Option<Finding> {
        let key = finding_key(code, place);
        let entry = self.by_key.get(&key)?;
        if entry.keys.iter().any(|k| untested.contains(k)) {
            return None;
        }
        self.pass_key(&key, now_ms, fx)
    }

    /// [`Findings::pass`] of the finding of store key `key`.
    pub fn pass_key(&mut self, key: &str, now_ms: i64, fx: &mut Effects) -> Option<Finding> {
        let entry = self.by_key.get_mut(key)?;
        entry.wake(now_ms, fx);
        if !entry.state.is_open() {
            return None;
        }
        entry.verified(now_ms, fx);
        entry.write(fx);
        Some(entry.view())
    }

    /// The operation of key `op_key`, which reports `code` at `place`, ran at `now_ms`
    /// without failing (module docs): a good run of the finding there when it carries a claim
    /// that holds `op_key`, or all [`GOOD_RUNS`] of the key at once when `settled` (an
    /// operation that runs once for good on its subject). It is `verified_fixed` once every key
    /// its claim holds has [`GOOD_RUNS`]; the claim's `good_runs` is the fewest any of them has,
    /// and the finding's row is written again only when that changes. `None`, with nothing
    /// changed, when it has no open finding there with a claim, or its claim doesn't hold
    /// `op_key`: a run before a claim, or of another operation or subject, doesn't count. Nor
    /// does a run in a build that doesn't hold the fix a build claimed. A `core.bug`'s place names
    /// its operation, so a run there counts for every key of the claim, whatever its subject.
    pub fn good_run(
        &mut self,
        code: &str,
        place: &Place,
        op_key: &str,
        settled: bool,
        now_ms: i64,
        fx: &mut Effects,
    ) -> Option<Finding> {
        let key = finding_key(code, place);
        self.good_run_of(&key, op_key, settled, now_ms, fx)
    }

    fn good_run_of(
        &mut self,
        key: &str,
        op_key: &str,
        settled: bool,
        now_ms: i64,
        fx: &mut Effects,
    ) -> Option<Finding> {
        let entry = self.by_key.get_mut(key)?;
        // No claim of this key, no count: it is left as it is, nothing written or published.
        let claim = entry.claim.as_mut()?;
        if claim["by"] == "build" && !self.fixed_here.contains(&entry.id) {
            return None;
        }
        let any_subject = entry.code == codes::CORE_BUG.code;
        let failed_ran = entry.runs.contains_key(op_key);
        if entry.runs.is_empty() || !(failed_ran || any_subject) {
            return None;
        }
        let told = any_subject && failed_ran && claim.get("failed_ran").is_none();
        if told {
            claim["failed_ran"] = Value::from(true);
        }
        let woke = entry.wake(now_ms, fx) || told;
        if !entry.state.is_open() {
            return None;
        }
        for (key, runs) in &mut entry.runs {
            let its = key == op_key;
            if !its && !any_subject {
                continue;
            }
            let had = *runs;
            *runs = if settled && its {
                had.max(GOOD_RUNS)
            } else {
                had + 1
            };
            if *runs != had {
                fx.rows.push(Row::KeyRuns(KeyRunsRow {
                    finding: entry.key.clone(),
                    op_key: Some(key.clone()),
                    runs: *runs,
                }));
            }
        }
        let fewest = entry.runs.values().copied().min().unwrap_or(0);
        let shown = entry
            .claim
            .as_ref()?
            .get("good_runs")
            .and_then(Value::as_u64);
        if shown != Some(fewest) {
            entry.claim.as_mut()?["good_runs"] = Value::from(fewest);
        }
        if fewest >= GOOD_RUNS {
            entry.verified(now_ms, fx);
        }
        if woke || shown != Some(fewest) || !entry.state.is_open() {
            entry.write(fx);
        }
        Some(entry.view())
    }

    /// A finished session of the app `app`, which began at `began_ms`: a good run of each open
    /// finding whose claim holds the key `ran(code, place)` gives (none when the session didn't
    /// run what failed there, or met it), when it began after the claim. Each session counts
    /// once, though an app may send it twice: the claim keeps the start of the last one counted
    /// (`sessions`, by app), and they come in order.
    pub fn app_session(
        &mut self,
        app: &str,
        began_ms: i64,
        ran: impl Fn(&str, &str) -> Option<String>,
        now_ms: i64,
        fx: &mut Effects,
    ) {
        let mut good = Vec::new();
        for entry in self.by_key.values_mut().filter(|e| e.state.is_open()) {
            let Some(claim) = entry.claim.as_mut() else {
                continue;
            };
            let Some(op_key) = ran(&entry.code, &entry.place) else {
                continue;
            };
            let claimed = claim["at"].as_str().and_then(parse_ts);
            let counted = claim
                .get("sessions")
                .and_then(|s| s.get(app))
                .and_then(Value::as_i64);
            if entry.runs.contains_key(&op_key)
                && claimed.is_some_and(|at| at.max(counted.unwrap_or(at)) < began_ms)
                && began_ms <= now_ms
            {
                claim["sessions"][app] = Value::from(began_ms);
                entry.write(fx);
                good.push((entry.key.clone(), op_key));
            }
        }
        for (key, op_key) in good {
            self.good_run_of(&key, &op_key, false, now_ms, fx);
        }
    }

    /// The finding of store key `key`, if there is one.
    pub fn by_key(&self, key: &str) -> Option<Finding> {
        self.by_key.get(key).map(|e| self.link(e.view()))
    }

    /// A claim of the fix of the finding of store key `key` (module docs): open, it is
    /// `verifying`, carrying `claim`. `None`, with nothing changed, when there is no such
    /// finding or it is closed.
    pub fn claim_key(&mut self, key: &str, claim: &Value, fx: &mut Effects) -> Option<Finding> {
        let entry = self.by_key.get_mut(key)?;
        if !entry.state.is_open() {
            return None;
        }
        entry.claimed(claim.clone(), fx);
        Some(entry.view())
    }

    /// `diagnostics.mark_fixed`, and any claim of `ids` (module docs): each becomes `verifying`,
    /// carrying `claim`; refused, with nothing changed, when one is no finding's id or closed.
    pub fn claim(
        &mut self,
        ids: &[String],
        claim: &Value,
        fx: &mut Effects,
    ) -> Result<Vec<Finding>, Refused> {
        let entries = self.with_ids(ids)?;
        if let Some(closed) = entries.iter().find(|e| !e.state.is_open()) {
            return Err(Refused::Closed(closed.id.clone()));
        }
        let views = entries
            .into_iter()
            .map(|e| {
                e.claimed(claim.clone(), fx);
                e.view()
            })
            .collect();
        Ok(self.linked(views))
    }

    /// The open findings with no claim that `claims` name (Appendix M "Claims from commits"):
    /// each finding's store key, its id, its newest occurrence's time and the time (Unix ms) of
    /// the newest commit naming it ([`Findings::claim_build`] decides).
    pub fn claimable(&self, claims: &[(String, i64)]) -> Vec<(String, String, i64, i64)> {
        self.by_key
            .values()
            .filter(|e| e.state.is_open() && e.claim.is_none())
            .filter_map(|e| {
                let commit_ms = claims
                    .iter()
                    .filter(|(id, _)| *id == e.id)
                    .map(|(_, ms)| *ms)
                    .max()?;
                Some((e.key.clone(), e.id.clone(), e.last_at_ms, commit_ms))
            })
            .collect()
    }

    /// The claims of build `build` at `now_ms` (Appendix M "Claims from commits"): `claims`
    /// pairs a finding id with the committer time (Unix ms) of the newest commit that names it.
    /// Each open finding with one of those ids (both, should two share it) that carries no claim
    /// is claimed by the build unless `came_back(key, last_at_ms, commit_ms)` says it happened
    /// under a build that already held the fix (the server's: by the environment records of
    /// its occurrences, [`super::Diagnostics::claim_from_build`]): a fix the problem hasn't met
    /// since. One that happened again under a build with the fix is not claimed by it again; a
    /// later commit naming it claims it. An id no
    /// finding has is left alone: the finding may never have happened on this PC. `build` is
    /// for display only.
    pub fn claim_build(
        &mut self,
        claims: &[(String, i64)],
        came_back: impl Fn(&str, i64, i64) -> bool,
        build: &str,
        now_ms: i64,
        fx: &mut Effects,
    ) -> Vec<Finding> {
        let claim = json!({"by": "build", "build": build, "at": format_ts(now_ms)});
        let mut entries: Vec<&mut Entry> = self
            .by_key
            .values_mut()
            .filter(|e| {
                e.state.is_open()
                    && e.claim.is_none()
                    && claims
                        .iter()
                        .filter(|(id, _)| *id == e.id)
                        .map(|(_, ms)| *ms)
                        .max()
                        .is_some_and(|commit_ms| !came_back(&e.key, e.last_at_ms, commit_ms))
            })
            .collect();
        entries.sort_by(|a, b| a.key.cmp(&b.key));
        entries
            .into_iter()
            .map(|e| {
                e.claimed(claim.clone(), fx);
                e.view()
            })
            .collect()
    }

    /// Fix run `run` was undone: the claim it made of the finding of store key `key` is taken
    /// back, whatever the finding's state now; `verifying` on it, the finding is `ongoing`
    /// again. A claim another run or you made stays.
    pub fn withdraw(&mut self, key: &str, run: &str, fx: &mut Effects) -> Option<Finding> {
        let entry = self.by_key.get_mut(key)?;
        let its = entry
            .claim
            .as_ref()
            .is_some_and(|c| c.get("fix_run").and_then(Value::as_str) == Some(run));
        if !its {
            return None;
        }
        entry.unclaimed();
        if entry.state == State::Verifying {
            entry.set(State::Ongoing, fx);
        }
        entry.write(fx);
        Some(entry.view())
    }

    /// The finding of `code` at `place`, if there is one.
    pub fn of(&self, code: &str, place: &Place) -> Option<Finding> {
        self.by_key
            .get(&finding_key(code, place))
            .map(|e| self.link(e.view()))
    }

    /// Ends every snooze whose time has come, as of `now_ms`.
    pub fn wake(&mut self, now_ms: i64, fx: &mut Effects) {
        for entry in self.by_key.values_mut() {
            if entry.wake(now_ms, fx) {
                entry.write(fx);
            }
        }
    }

    /// The earliest time (Unix ms) a snooze ends, if one is snoozed.
    pub fn next_wake(&self) -> Option<i64> {
        self.by_key
            .values()
            .filter(|e| e.state == State::Snoozed)
            .filter_map(|e| e.snoozed_until_ms)
            .min()
    }

    /// The findings not yet aged out as of `now_ms`, in `state` and with `needs_you` when
    /// given, and how many were left out past [`MAX_LISTED`] (module docs).
    pub fn list(&self, state: Option<State>, needs_you: Option<bool>, now_ms: i64) -> Listed {
        let ago =
            |d: Duration| now_ms.saturating_sub(i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        let (aged, unpinned) = (ago(KEEP_FOR), ago(PINNED_AFTER_FIX));
        let mut kept: Vec<&Entry> = self
            .by_key
            .values()
            .filter(|e| {
                e.state.is_open()
                    || e.last_at_ms >= aged
                    || (e.state == State::VerifiedFixed
                        && e.verified_fixed_at_ms.is_some_and(|at| at > unpinned))
            })
            .filter(|e| state.is_none_or(|s| e.state == s))
            .filter(|e| needs_you.is_none_or(|n| e.needs_you() == n))
            .collect();
        kept.sort_by_key(|e| {
            (
                Reverse(e.needs_you()),
                Reverse(e.state.is_open()),
                Reverse(e.last_at_ms),
                e.key.as_str(),
            )
        });
        let left_out = kept.len().saturating_sub(MAX_LISTED);
        kept.truncate(MAX_LISTED);
        kept.sort_by_key(|e| {
            (
                self.not_checked(e),
                Reverse(e.needs_you()),
                e.code.as_str(),
                e.place.as_str(),
            )
        });
        let views = kept.into_iter().map(Entry::view).collect();
        Listed {
            findings: self.linked(views),
            left_out: u64::try_from(left_out).unwrap_or(u64::MAX),
        }
    }

    /// Every finding at a file or QML place (`file:<name>`, `qml:<file>[:<line>][ (<category>)]`): its id, its
    /// place and whether operation `op` ever met it, in any episode.
    pub fn at_places(&self, op: &str) -> Vec<(String, String, bool)> {
        self.by_key
            .values()
            .filter(|e| e.place.starts_with("file:") || e.place.starts_with("qml:"))
            .map(|e| (e.id.clone(), e.place.clone(), e.ops.contains(op)))
            .collect()
    }

    /// The finding `id` (the one last seen, should two share it) and its store key.
    pub fn get(&self, id: &str) -> Option<(Finding, String)> {
        self.by_key
            .values()
            .filter(|e| e.id == id)
            .max_by_key(|e| (e.last_at_ms, e.key.as_str()))
            .map(|e| (self.link(e.view()), e.key.clone()))
    }

    /// The findings with each of `ids`; refused, with nothing changed, when one has none.
    fn with_ids(&mut self, ids: &[String]) -> Result<Vec<&mut Entry>, Refused> {
        if let Some(unknown) = ids
            .iter()
            .find(|id| !self.by_key.values().any(|e| &e.id == *id))
        {
            return Err(Refused::Unknown(unknown.clone()));
        }
        let mut entries: Vec<&mut Entry> = self
            .by_key
            .values_mut()
            .filter(|e| ids.contains(&e.id))
            .collect();
        entries.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(entries)
    }

    /// `diagnostics.seen`: each `new` or `came_back` one of `ids` becomes `ongoing`.
    pub fn seen(&mut self, ids: &[String], fx: &mut Effects) -> Result<Vec<Finding>, Refused> {
        let entries = self.with_ids(ids)?;
        let views = entries
            .into_iter()
            .map(|e| {
                if matches!(e.state, State::New | State::CameBack) && e.set(State::Ongoing, fx) {
                    e.write(fx);
                }
                e.view()
            })
            .collect();
        Ok(self.linked(views))
    }

    /// `diagnostics.snooze`: `snoozed` until `until_ms`, which is after `now_ms`; only an open
    /// finding. A claim it carries stays.
    pub fn snooze(
        &mut self,
        id: &str,
        until_ms: i64,
        now_ms: i64,
        fx: &mut Effects,
    ) -> Result<Vec<Finding>, Refused> {
        let entries = self.with_ids(&[id.to_string()])?;
        if entries.iter().any(|e| !e.state.is_open()) {
            return Err(Refused::Closed(id.to_string()));
        }
        if until_ms <= now_ms {
            return Err(Refused::NotFuture(until_ms));
        }
        let views = entries
            .into_iter()
            .map(|e| {
                e.set(State::Snoozed, fx);
                e.snoozed_until_ms = Some(until_ms);
                e.write(fx);
                e.view()
            })
            .collect();
        Ok(self.linked(views))
    }

    /// The store pruned the closed findings of `keys` ([`super::Store::take_forgotten`]): they
    /// go here too, but for one that came back meanwhile.
    pub fn forget(&mut self, keys: &[String]) {
        for key in keys {
            if self.by_key.get(key).is_some_and(|e| !e.state.is_open()) {
                self.by_key.remove(key);
            }
        }
    }

    /// `diagnostics.dismiss`: `dismissed` as of `now_ms`, its keys cleared.
    pub fn dismiss(
        &mut self,
        id: &str,
        now_ms: i64,
        fx: &mut Effects,
    ) -> Result<Vec<Finding>, Refused> {
        let entries = self.with_ids(&[id.to_string()])?;
        let views = entries
            .into_iter()
            .map(|e| {
                if e.set(State::Dismissed, fx) {
                    e.dismissed_at_ms = Some(now_ms);
                    e.clear_keys(fx);
                    e.write(fx);
                }
                e.view()
            })
            .collect();
        Ok(self.linked(views))
    }

    /// What `disk_filling` knows now of the volumes: `looked_at`, the places of those that hold a
    /// folder it reads, and `written`, of those that hold the workspace or the suite's local data
    /// (each `None` while it can't be told). A finding at a volume it doesn't look at is not
    /// checked any more (module docs). Another one than the `written` about to fill, such as one
    /// that holds only the model folder, keeps no record of the suite from being written, so it
    /// causes nothing: what it held back may notify now.
    pub fn volumes(
        &mut self,
        looked_at: Option<BTreeSet<String>>,
        written: Option<BTreeSet<String>>,
        fx: &mut Effects,
    ) {
        let written = written.or_else(|| self.written.clone());
        if self.volumes != looked_at || self.written != written {
            let before = self.away();
            (self.volumes, self.written) = (looked_at, written);
            self.moved |= self.away() != before;
            looks_changed(&codes::DISK_FILLING, fx);
        }
    }

    /// The core looks at the workspaces `ids` now, the open ones and the default (`None`: it
    /// can't be told): a finding of [`AT_A_WORKSPACE`] at another is not checked any more (module
    /// docs).
    pub fn workspaces(&mut self, ids: Option<BTreeSet<String>>, fx: &mut Effects) {
        if self.workspaces != ids {
            let before = self.away();
            self.workspaces = ids;
            self.moved |= self.away() != before;
            for code in AT_A_WORKSPACE {
                looks_changed(code, fx);
            }
        }
    }

    /// The checks of the backup drives listed now are `ids` (`backup.drive.<destination id>`;
    /// `None`: it can't be told): what the check of another found is not checked any more (module
    /// docs).
    pub fn backup_drives(&mut self, ids: Option<BTreeSet<String>>, fx: &mut Effects) {
        if self.drives != ids {
            let before = self.away();
            self.drives = ids;
            self.moved |= self.away() != before;
            looks_changed(&codes::CHECK_BACKUP_DRIVE, fx);
        }
    }

    /// Whether a finding of a backup drive's check is open, so that [`Findings::backup_drives`]
    /// matters.
    pub fn at_a_backup_drive(&self) -> bool {
        let mut open = self.by_key.values().filter(|e| e.state.is_open());
        open.any(|e| e.code == codes::CHECK_BACKUP_DRIVE.code)
    }

    /// The keys of the findings not checked any more.
    fn away(&self) -> BTreeSet<String> {
        let away = self.by_key.values().filter(|e| self.not_checked(e));
        away.map(|e| e.key.clone()).collect()
    }

    /// Whether what the suite looks at changed so that an open finding moved in or out of those
    /// not checked any more, since this was last asked.
    pub fn take_moved(&mut self) -> bool {
        std::mem::take(&mut self.moved)
    }

    /// Whether `e` is open at a place the suite doesn't look at (module docs, "Not checked any
    /// more").
    fn not_checked(&self, e: &Entry) -> bool {
        if !e.state.is_open() {
            return false;
        }
        let away = |looked_at: &Option<BTreeSet<String>>, place: &str| {
            looked_at.as_ref().is_some_and(|l| !l.contains(place))
        };
        match e.place.split_once(':') {
            Some(("volume", _)) if e.code == codes::DISK_FILLING.code => {
                away(&self.volumes, &e.place)
            }
            Some(("workspace", id)) if AT_A_WORKSPACE.iter().any(|c| c.code == e.code) => {
                away(&self.workspaces, id)
            }
            Some(("check", id)) if e.code == codes::CHECK_BACKUP_DRIVE.code => {
                away(&self.drives, id)
            }
            _ => false,
        }
    }

    /// Whether `e` is a full volume the suite writes no records to ([`Findings::volumes`]).
    fn unwritten(&self, e: &Entry) -> bool {
        e.code == codes::DISK_FILLING.code
            && self.written.as_ref().is_some_and(|w| !w.contains(&e.place))
    }

    /// The open findings that cause others (module docs, "Inhibition"), by the code of the
    /// findings they cause, each list oldest first. Only a finding whose code needs you holds
    /// others back.
    fn causes(&self) -> HashMap<&'static str, Vec<&Entry>> {
        let mut by: HashMap<&'static str, Vec<&Entry>> = HashMap::new();
        for e in self.by_key.values().filter(|e| {
            e.state.is_open() && e.needs_you() && !self.unwritten(e) && !self.not_checked(e)
        }) {
            for caused in codes_meta::meta(&e.code).map_or(&[][..], |m| m.causes) {
                by.entry(*caused).or_default().push(e);
            }
        }
        for open in by.values_mut() {
            open.sort_by_key(|e| (e.first_at_ms, e.key.as_str()));
        }
        by
    }

    /// The open finding that caused `entry` (module docs, "Inhibition"): of the open findings
    /// in `causes` ([`Findings::causes`]) that cause its code, the one at its own place, else
    /// the one that happened first; `None` when `entry` is closed or none is open.
    fn cause_of<'a>(
        causes: &HashMap<&'static str, Vec<&'a Entry>>,
        entry: &Entry,
    ) -> Option<&'a Entry> {
        if !entry.state.is_open() {
            return None;
        }
        let open: Vec<&Entry> = causes
            .get(entry.code.as_str())?
            .iter()
            .copied()
            .filter(|c| c.key != entry.key)
            .collect();
        open.iter()
            .find(|c| c.place == entry.place)
            .or_else(|| open.first())
            .copied()
    }

    /// `view` with its `not_checked`, `caused_by` and `causes` (module docs).
    fn link(&self, view: Finding) -> Finding {
        self.linked(vec![view]).remove(0)
    }

    /// `views` with their `not_checked`, `caused_by` and `causes` (module docs).
    fn linked(&self, mut views: Vec<Finding>) -> Vec<Finding> {
        for view in &mut views {
            view.not_checked = self
                .by_key
                .get(&key_of(&view.code, &view.place))
                .is_some_and(|e| self.not_checked(e));
        }
        let causes = self.causes();
        if causes.is_empty() {
            return views;
        }
        // Each open cause's key, with the ids of the open findings it caused, sorted.
        let mut caused: HashMap<&str, Vec<String>> = HashMap::new();
        for e in self.by_key.values() {
            if let Some(cause) = Findings::cause_of(&causes, e) {
                caused
                    .entry(cause.key.as_str())
                    .or_default()
                    .push(e.id.clone());
            }
        }
        for ids in caused.values_mut() {
            ids.sort();
        }
        for view in &mut views {
            let Some(entry) = self.by_key.get(&key_of(&view.code, &view.place)) else {
                continue;
            };
            view.caused_by = Findings::cause_of(&causes, entry).map(|c| c.id.clone());
            view.causes = caused.get(entry.key.as_str()).cloned().unwrap_or_default();
        }
        views
    }

    /// The finding of store key `key` as its notification shows it, and whether its code
    /// warns of work about to be lost (`imminent_loss`), when it is due one now: it is `new`
    /// or `came_back`, its code needs you, and no open finding caused it (module docs,
    /// "Inhibition"), and its notification for this change isn't settled yet
    /// ([`Findings::settle`]). `None` otherwise: seen, claimed, verified or dismissed since, held
    /// back by its cause, not checked any more, or notified already.
    pub fn toast_due(&self, key: &str) -> Option<(Finding, bool)> {
        let entry = self.by_key.get(key)?;
        if entry.toasted
            || !matches!(entry.state, State::New | State::CameBack)
            || !entry.needs_you()
            || self.not_checked(entry)
        {
            return None;
        }
        if Findings::cause_of(&self.causes(), entry).is_some() {
            return None;
        }
        let imminent = codes_meta::meta(&entry.code).is_some_and(|m| m.imminent_loss);
        Some((self.link(entry.view()), imminent))
    }

    /// The id of the finding of store key `key` when it is closed: its notification goes.
    pub fn closed(&self, key: &str) -> Option<String> {
        let entry = self.by_key.get(key)?;
        (!entry.state.is_open()).then(|| entry.id.clone())
    }

    /// The notification of the finding of store key `key` for its current change is settled:
    /// posted, refused by the notifier, or in a summary; [`Findings::toast_due`] says `None` until
    /// it changes again.
    pub fn settle(&mut self, key: &str, fx: &mut Effects) {
        if let Some(entry) = self.by_key.get_mut(key) {
            entry.toasted = true;
            fx.rows.push(entry.row());
        }
    }

    /// The findings loaded at start whose notification an earlier run of the core left held back
    /// may notify, the oldest first; [`Findings::toast_due`] decides, as their causes may still
    /// be open.
    pub(crate) fn unsettled(&self, fx: &mut Effects) {
        let mut due: Vec<&Entry> = self.by_key.values().filter(|e| !e.toasted).collect();
        due.sort_by_key(|e| (e.last_at_ms, e.key.as_str()));
        for e in due {
            e.may_notify(fx);
        }
    }

    /// A finding that caused others closed, or what the suite looks at changed (`fx.released`): the
    /// open findings of these codes may notify now, since they were held back;
    /// [`Findings::toast_due`] decides, as another open cause may still hold one back.
    pub(crate) fn release(&self, fx: &mut Effects) {
        let codes = std::mem::take(&mut fx.released);
        if codes.is_empty() {
            return;
        }
        let mut open: Vec<&Entry> = self
            .by_key
            .values()
            .filter(|e| e.state.is_open() && codes.contains(&e.code.as_str()))
            .collect();
        open.sort_by_key(|e| (e.first_at_ms, e.key.as_str()));
        for e in open {
            e.may_notify(fx);
        }
    }

    /// How many things need you (QA-116's count): the open findings whose code needs you but
    /// those `verifying` (you have acted: a claimed fix or recovery's put-back), less those an
    /// open finding caused, which count with their cause, and those not checked any more (module
    /// docs).
    pub fn needs_you(&self) -> u64 {
        let causes = self.causes();
        let n = self
            .by_key
            .values()
            .filter(|e| e.state.is_open() && e.state != State::Verifying && e.needs_you())
            .filter(|e| !self.not_checked(e) && Findings::cause_of(&causes, e).is_none())
            .count();
        u64::try_from(n).unwrap_or(u64::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::place::Component;

    #[test] // spec: QA-113
    fn finding_id_is_f_and_6_hex_of_code_and_place() {
        // SHA-256 of "store.disk_full\nworkspace:0123456789abcdef", worked out outside the
        // suite: 571a9d9ccce880deed9a98406a40a0af55c83611e711d897b3378a59c5f80b20.
        let place = Place::new(Component::Workspace, "0123456789abcdef");
        assert_eq!(
            finding_key("store.disk_full", &place),
            "571a9d9ccce880deed9a98406a40a0af55c83611e711d897b3378a59c5f80b20"
        );
        assert_eq!(finding_id("store.disk_full", &place), "F-571a9d");
    }

    /// QA-114: a good run counts only against a claim: a snoozed finding with none, its snooze
    /// over, is left as it is, nothing written or published.
    #[test] // spec: QA-114
    fn a_good_run_without_a_claim_changes_nothing() {
        let place = Place::new(Component::Process, "lil-core");
        let code = "cap.reservations_held";
        let mut findings = Findings::load(Vec::new(), Vec::new());
        let mut fx = Effects::default();
        let keep = || Kept {
            message: "held".into(),
            data: None,
            span: None,
            env_record: None,
            run: None,
        };
        findings.occur(
            code,
            &place,
            Some("op:a"),
            1_000,
            Duration::ZERO,
            keep,
            &Named::default(),
            0,
            &mut fx,
        );
        let id = finding_id(code, &place);
        findings.snooze(&id, 2_000, 1_000, &mut fx).unwrap();
        let mut fx = Effects::default();
        assert!(
            findings
                .good_run(code, &place, "op:a", false, 3_000, &mut fx)
                .is_none()
        );
        assert!(
            fx.rows.is_empty() && fx.events.is_empty(),
            "{:?}",
            fx.events
        );
        assert_eq!(findings.of(code, &place).unwrap().state, State::Snoozed);
    }

    /// QA-114: its detector or check passing verifies an open finding, with or without a claim;
    /// a pass changes nothing else.
    #[test] // spec: QA-114
    fn a_pass_verifies_an_open_finding_and_nothing_else() {
        let place = Place::new(Component::Workspace, "0123456789abcdef");
        let code = "store.disk_full";
        let mut findings = Findings::load(Vec::new(), Vec::new());
        let mut fx = Effects::default();
        assert!(findings.pass(code, &place, 1_000, &mut fx).is_none());
        assert!(fx.rows.is_empty() && fx.events.is_empty(), "no finding yet");
        let keep = || Kept {
            message: "full".into(),
            data: None,
            span: None,
            env_record: None,
            run: None,
        };
        findings.occur(
            code,
            &place,
            None,
            1_000,
            Duration::ZERO,
            keep,
            &Named::default(),
            0,
            &mut fx,
        );

        let mut fx = Effects::default();
        let passed = findings.pass(code, &place, 2_000, &mut fx).unwrap();
        assert_eq!(passed.state, State::VerifiedFixed);
        assert_eq!(
            fx.events,
            vec![changed(&passed.id, State::VerifiedFixed, Some(State::New))]
        );
        assert!(
            matches!(&fx.rows[..], [Row::Finding(r)] if r.verified_fixed_at_ms == Some(2_000)),
            "{:?}",
            fx.rows
        );

        let mut fx = Effects::default();
        assert!(findings.pass(code, &place, 3_000, &mut fx).is_none());
        assert!(
            fx.rows.is_empty() && fx.events.is_empty(),
            "a closed one stays"
        );
        // It happening again brings it back.
        findings.occur(
            code,
            &place,
            None,
            4_000,
            Duration::from_secs(4),
            keep,
            &Named::default(),
            0,
            &mut fx,
        );
        assert_eq!(findings.of(code, &place).unwrap().state, State::CameBack);
    }

    /// QA-111, QA-113: the page of a code that can be not checked any more names a button, in
    /// quotes, exactly when the code has a fix: the panel tells by the quotes whether to say that
    /// its buttons come back (`notCheckedTodo` in DiagnosticsText.js).
    #[test] // spec: QA-111, QA-113
    fn a_page_quotes_a_button_when_its_code_has_a_fix() {
        let others = [&&codes::DISK_FILLING, &&codes::CHECK_BACKUP_DRIVE];
        for code in AT_A_WORKSPACE.iter().chain(others) {
            let page = lil_protocol::explanations::page(code.code).expect("its page");
            let fixes = codes_meta::meta(code.code).expect("its row").fixes;
            assert_eq!(
                page.todo.contains('"'),
                !fixes.is_empty(),
                "{}: {}",
                code.code,
                page.todo
            );
        }
    }

    #[test] // spec: QA-113
    fn states_read_as_they_are_written() {
        for state in State::ALL {
            assert_eq!(State::parse(state.as_str()), Some(state));
            assert_eq!(
                serde_json::to_value(state).unwrap(),
                Value::from(state.as_str())
            );
        }
    }
}
