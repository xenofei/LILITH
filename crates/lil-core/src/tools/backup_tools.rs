//! The backup tools (Appendix L "Tools"; CORE-058, CORE-108, CORE-109, OPS-078), the `backups`
//! topic, and the `backup.run` and `backup.restore` jobs.
//!
//! | Tool | Effect | Arguments | Answer |
//! |---|---|---|---|
//! | `backup.status` | read | `{}` | the state, its line, each destination and the run that is out ([`status::Status`]) |
//! | `backup.destinations` | read | `{}` | `{destinations: [record], candidates: [drive]}` |
//! | `backup.list` | read | `{destination, cursor?}` | `{destination, backups, next_cursor?}`, newest first |
//! | `backup.run` | write, a job | `{destination?, tag?}` | `{job}`; the job's result `{results}` |
//! | `backup.destination_add` | write, asks every caller; the app (`ui:*`) only | `{kind: "drive", volume_guid, label?}` | `{destination, recovery_sheet}` |
//! | `backup.destination_remove` | write, asks every caller | `{id}` | `{id}` |
//! | `backup.restore` | write, a job | `{destination, backup_id, what, to}` | `{job}`; the job's result `{folder, outcome, files, bytes, verified, mismatched, overlay}` |
//!
//! Every tool declares the module `backup`, which isn't a project module ID, so each can be
//! called whatever a project's `modules` says. The reads are for every caller; `backup.run`,
//! `backup.restore` and `backup.destination_remove` are for `ui:*` and `cli` only, and
//! `backup.destination_add` for `ui:*` only, so its recovery sheet reaches the app's panel and
//! never a terminal an agent's shell may read. Any other caller gets `caller.not_allowed`
//! before anything runs or is asked (the two that ask refuse in their facts function, so no
//! confirmation is made for such a call).
//!
//! **The run's lock.** `backup.run` takes the core's [`BackupLock`](crate::backup::BackupLock)
//! before it submits its job (held: `backup.busy`, no job), and keeps it in a slot under a token
//! the job's arguments carry: the job's handler takes it from there, and a job that ends
//! without running (cancelled while queued) lets it go in its completion. `running` in the
//! status comes from that slot.
//!
//! **Restore** (Appendix L "Restore"; [`restore`]). `backup.restore` makes every check before
//! restic restores anything, each refusal in Appendix L's words and with no job: the folder
//! (absolute, missing or empty, outside the registered workspaces, the settings folder and the
//! local data folders, not synced), then the lock (held by a run or another restore:
//! `backup.busy`, in the words of the one out), the drive, the password's entry, and through
//! restic the backup (`snapshots`; a short id two backups share is refused), its
//! `stage-map.json` (`dump`), whether it holds what was picked and its size (`ls`; a file named
//! in another case is looked for in the workspace's listing, and restored as the backup names
//! it; a whole workspace counts its stage folder twice, as the overlay copies it again), and the
//! room for it. Every restic call meets a stale lock with `restic unlock` and one retry
//! (OPS-081). It then holds the lock and what it checked in a slot under a token the job's
//! arguments carry, so the job's row holds no path; the job keeps no copy of the call's
//! arguments either (no `origin`), and a restart never holds it for later: it is interrupted.
//! The job restores each part of the plan, verifies, and for a whole workspace overlays and
//! writes `restore.json`, in the phases `restore`, `verify` and `overlay`; a manifest it can't
//! read, and a staged copy that doesn't match the map (not put in place), are listed in
//! `mismatched` with the files that don't match. Its result's `folder` and `mismatched` reach
//! `ui:*` and `cli` callers only ([`crate::jobs::record::OWNER_ONLY`]). A job that ends without
//! running lets its slot go in its completion.
//!
//! **Secrets** (Appendix L "The password", "The recovery sheet"). The password is made, or read
//! from the first destination's entry, inside `backup.destination_add`, given to restic only
//! through the operation that answers its password command, and saved to the new destination's
//! entry. The recovery sheet goes once, in the answer to the `ui:*` caller that made the
//! password: the stored outcome of the call's idempotency key holds `recovery_sheet: null`
//! ([`ToolMeta::stored`]). No log line, event, job or confirmation record holds either. When
//! the sheet doesn't reach its caller in a stored answer (the row can't be finished because the
//! `state.db` fails just then, or the answer was cut), nobody would see it, and every later
//! drive would inherit a password nobody has: the add that made the password is undone as a
//! failed add is (its record, its password's entry, the folders it made), the answer is
//! `state.unavailable` "Nothing was added. Add <label> as a backup drive again.", and the
//! dispatcher releases the key, so a retry with it adds the drive as a new call
//! ([`ToolMeta::finished`]). A call that ends before that hook (a panic, a dropped future) is
//! undone the same way, by the drop of what the add left in its call's hold
//! ([`CallHold`](crate::tools::CallHold)), and its key is released too. The add stands only once
//! the app that asked says its sheet is on screen: `backup/sheet_shown` from the session that
//! got the answer ([`Backups::sheet_shown`]), within [`Setup::sheet_ack_within`] (2 minutes)
//! of the answer reaching the pipe. A stored answer that doesn't reach its caller (its
//! connection closed first, or the write failed: the connection tells,
//! [`FinishedCall::delivery`]), or whose sheet isn't acknowledged in that wait or before that
//! connection ends, showed the sheet to nobody known: its key is released and the add undone
//! the same way, the lock held till then, and a late acknowledgement is refused. An add that
//! makes the password is marked in the suite `state.db` before its record is saved, and the mark
//! goes once its sheet is acknowledged (before that answer, so a core that stops after it keeps
//! the add) or the add is undone: a core that stopped in between checks it at its next start:
//! kept from runs, lists and restores before anything is served (shown only as `checking`, and
//! removable), and undone unless its repository holds a backup already or another destination
//! names it ([`Backups::hide_unseen`], [`Backups::undo_unseen`]). Its add's key is released
//! before anything is served that could replay it, so no retry is answered with its stored
//! `ok`: a key in the suite `state.db` at the start, a workspace's by that workspace's own
//! read-write open, before the workspace serves ([`WorkspaceHub::open`]); till then it is
//! pending in the mark, and the drive is decided without it. The core never touches the
//! `state.db` of a workspace it doesn't have open. A key that can't be released yet leaves the
//! drive as it is and refuses that retry ([`ToolMeta::replay`]). A remove of a destination
//! with a mark flags the mark first, so a later start only clears it.
//! That answer not in the pipe within 30 seconds of being ready (lines queued before it
//! included) counts as not written, and is never written: the router's deadline
//! (`CoreConfig::deliver_within`). A client that never reads is caught only once the pipe's
//! buffer is full. An add that took the existing password made no sheet: it is kept, and an
//! answer that couldn't be stored is the dispatcher's usual `state.unavailable` with
//! `data.ran: true`.
//!
//! **One change of the destinations at a time.** `backup.destination_add` runs from its checks to
//! its password's entry under one lock (an add that made the password, until its call's answer is
//! settled and its sheet acknowledged: the guard is in the call's hold, so every end of the call lets it go),
//! which `backup.destination_remove` takes too, and makes its checks again under it: of two adds at
//! once, the second finds the first's destination and takes its password, so one password still
//! covers every repository, and only the first gives a recovery sheet. A `backup.list` while a run
//! is out is `backup.busy`.
//!
//! **Events** on `backups`: `backup_changed {kind, state, line, destination, phase, job}` after a
//! destination is added or removed, and when a run starts, changes phase or destination, and
//! ends. `destination` is the id of the one destination it is about (null at the end of a run
//! of several), `phase` the phase the run is in for it (staging as a run starts; null after an
//! add or remove and as a run ends), `job` the id of the run's job (null after an add or
//! remove, and for a run whose job couldn't be submitted). A run's first change, its
//! announcement, comes once its job is submitted, before its other changes: from the call that
//! submitted the job or from the job once it has the lock, whichever is first. Its snapshot is
//! the status as an agent gets it (no paths). No event holds a path, the password or the sheet;
//! `line` can name a destination by its label (a drive unseen, a failed run).
//!
//! **Sending the changes.** They are queued, in the order made, and one task sends them one at
//! a time. Each keeps the run that was out when it was queued: a run's changes, its
//! announcement included, are `running` with their phase even when the run ended before they
//! were sent, and only its end, queued once the run let go, has the state the run left. With
//! no run out, the state is read when the change is sent, from the suite `state.db`, which a
//! run's stage parks for its pause: only that task waits on it for a change, never a run
//! (which queues its phases and goes on) nor `backup.run` (which queues its announcement). An
//! add, a remove and a run's end wait until their change is sent, so it comes before their
//! answer or the job's end.
//!
//! [`FinishedCall::delivery`]: super::registry::FinishedCall::delivery
//! [`restore`]: crate::backup::restore
//! [`WorkspaceHub::open`]: crate::workspace::WorkspaceHub::open

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use lil_platform::volume::Volume;
use lil_platform::{Clock, Env};
use lil_protocol::app::{BackupRemoveFacts, ConfirmFacts};
use lil_protocol::codes::{self, CodeSpec};
use lil_protocol::{CallerKind, EffectClass, ErrorBody, Listed};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::paging::{offset_of, offset_page};
use super::registry::{CallCtx, ConfirmPolicy, Registry, ToolMeta, facts_fn, typed_tool};
use crate::backup::drive::{self, Found, Marker, Missing, Protected, WhyNot};
use crate::backup::records::{self, DEFAULT_LABEL, KIND_DRIVE, LastBackup, Record, RunOutcome};
use crate::backup::restic::{self, Message, RepoAddr, Restic};
use crate::backup::run::{self as backup_run, Phase, RunResult, Setup};
use crate::backup::secret::{self, entry};
use crate::backup::status::{self, Known, Running, Status};
use crate::backup::{BackupGuard, Shared, stage};
use crate::events::{
    CORE_PROCESS, EventBus, FailureLatch, Op, PlaceComponent, PlacedSink, spawn_watched,
};
use crate::jobs::JobSummary;
use crate::state::{StateError, StateRegistry, WorkspaceRef};
use crate::store::FailPoints;

mod add;
mod doctor;
mod left;
mod reconnect;
mod restore;
mod run;
mod sheet;

use add::without_sheet;
pub(crate) use doctor::{DRIVE_CHECK, DoctorLine};
use left::{HeldKey, Left};
pub use restore::RestoreJob;
use restore::{RestoreArgs, RestoreSlot};
pub use run::{RUN_KIND, RunJob};
pub use sheet::SheetAnswer;
use sheet::{Ack, OpenAdd, SettledSheet};

/// The module every backup tool declares.
pub const BACKUP_MODULE: &str = "backup";

/// The kind of `backup.restore`'s job.
pub const RESTORE_KIND: &str = "backup.restore";

/// The topic of `backup_changed`.
pub const TOPIC: &str = "backups";

/// `caller.not_allowed`'s message for an agent's `backup.run`, `backup.destination_add` or
/// `backup.destination_remove` (Appendix L).
pub const NOT_ALLOWED: &str = "Backups are started by you, in the Backups panel or with lil \
                               backup; this session can only read their state.";

/// `caller.not_allowed`'s message for `backup.destination_add` from `lil` (a `cli` caller,
/// which an agent's shell may be): a drive is added in the app, whose panel alone gets the
/// recovery sheet (Appendix L).
pub const ADD_IN_PANEL: &str = "Add a backup drive in the Backups panel.";

/// `backup.no_destination`'s message.
pub const NO_DESTINATION: &str = "There is no backup drive yet. Add one in the Backups panel.";

/// The temp name the marker file is written under, beside it.
const MARKER_TEMP: &str = ".lilith-destination.json.tmp";

/// The most measurements [`Backups::needed`] keeps.
const NEEDED_KEPT: usize = 16;

/// A run slot's token: random, so a job an earlier core left never matches a new slot.
fn new_token() -> u64 {
    let mut bytes = [0u8; 8];
    lil_platform::ids::random_bytes(&mut bytes)
        .expect("the operating system random generator failed");
    u64::from_le_bytes(bytes)
}

/// One call, by its idempotency scope (`<caller>|<workspace id>`) and key, as the dispatcher
/// tells calls apart.
type CallKey = (String, String);

/// The longest a test's fail point holds the core ([`Backups::held_at`]): a safety net, never
/// a test's way to go on ([`FailPoints::hold_ran_out`]).
const SUBMITTED_HOLD: std::time::Duration = std::time::Duration::from_secs(60);

/// One `backup_changed`, queued (module docs, "Sending the changes").
struct Change {
    destination: Option<String>,
    phase: Option<Phase>,
    job: Option<String>,
    /// The run that was out when it was queued, if any: the change's state and line are of
    /// then, not of when it is sent.
    running: Option<Running>,
    /// Told once it is sent.
    sent: Option<tokio::sync::oneshot::Sender<()>>,
}

/// What the run slot holds while a run is out (module docs).
struct RunSlot {
    token: u64,
    /// The lock, until the job's handler takes it.
    guard: Option<BackupGuard>,
    running: Running,
    /// The run's first destination.
    first: String,
    /// The job the run was announced as ([`Backups::announce`]); none before.
    job: Option<String>,
}

/// The backup tools' services: the core's backup operations, how they reach restic and this
/// PC, and the run that is out.
pub struct Backups {
    me: Weak<Backups>,
    env: Env,
    shared: Shared,
    setup: Setup,
    states: Arc<StateRegistry>,
    clock: Arc<dyn Clock>,
    events: Arc<EventBus>,
    fp: Arc<FailPoints>,
    slot: Mutex<Option<RunSlot>>,
    /// Held from the checks of a `backup.destination_add` to its password's entry (and, for
    /// one that made the password, its mark), by the undo of such an add, and by a
    /// `backup.destination_remove`: one change of the destinations at a time, so two adds
    /// never both make a password (Appendix L "The password"). An add that made the password
    /// lets it go before it waits for its sheet's acknowledgement; until it is settled, every
    /// other add and reconnect is refused instead ([`Backups::sheet_wait`]).
    changing: Arc<tokio::sync::Mutex<()>>,
    /// Where `backup_changed`s are queued, for the task that sends them (module docs).
    changes: OnceLock<tokio::sync::mpsc::UnboundedSender<Change>>,
    /// What a backup would read now, by the call (scope and key) of the add that measured it,
    /// so an add walks the workspace once: when it asks, not again for its retry or its body.
    needed: Mutex<Vec<(CallKey, u64)>>,
    /// The restore out, from its call to its job (module docs, "Restore").
    restoring: Mutex<Option<RestoreSlot>>,
    /// The new drives marked as unseen ([`records::Unseen`]): from an add's mark till its
    /// sheet is acknowledged or it is undone, and those a stopped core left, from this start
    /// till each is undone or kept ([`Backups::hide_unseen`]). Never backed up to, listed by
    /// `backup.list` or restored from ([`Backups::records`]).
    unseen_hidden: Mutex<Vec<String>>,
    /// Those of `unseen_hidden` a stopped core left, till this start's pass undoes or keeps
    /// each, with where the pass is with it: listed by `backup.destinations` and
    /// `backup.status` as `checking` ([`Backups::shown`]), and while any is left,
    /// `backup.destination_add` is refused ([`Backups::plan_add`]).
    unseen_left: Mutex<Vec<(String, Left)>>,
    /// The marks couldn't be read at this start ([`Backups::hide_unseen`]): every add is
    /// refused till the next start.
    marks_unread: AtomicBool,
    /// `suite.toml` lists a destination that isn't valid: only the first read that finds one is
    /// reported ([`Backups::all_records`]), as a running backup's status is read every 5 s.
    left_out: FailureLatch,
    /// The idempotency keys of the adds a stopped core left marked that this start couldn't
    /// release, and of the adds undone whose key couldn't be released ([`Backups::undo_add`]),
    /// as `(scope, key, destination id, label)`, the label `None` when no record gave one: a
    /// retry with one is never answered with its stored `ok` ([`Backups::refuse_replay`]).
    held_keys: Mutex<Vec<HeldKey>>,
    /// The workspaces opened read-write while the new drives' marks couldn't be read
    /// ([`Backups::release_pending`]): which keys are pending there is unknown, so every
    /// replay of a stored `backup.destination_add` there is refused till a read succeeds.
    blind: Mutex<Vec<String>>,
    /// The left drives found away whose drive (its volume and marker) was connected at the last
    /// look of [`Backups::retry_left`], at most [`Setup::away_poll`] ago: the words for them
    /// ([`Backups::still_checking`]) read this, never the volumes.
    away_here: Mutex<Vec<String>>,
    /// The ids of the removed drives whose password's entry couldn't be removed, for the left
    /// drives' retry ([`Backups::retry_passwords`]). A core that stops forgets them: the entry
    /// then stays in Credential Manager.
    passwords_left: Mutex<Vec<String>>,
    /// By destination id: each add that made the password whose entry left `open_adds`, for a
    /// late `backup/sheet_shown` ([`Backups::sheet_shown`]).
    settled_sheets: Mutex<std::collections::HashMap<String, SettledSheet>>,
    /// The adds that made the password whose answer isn't settled yet ([`OpenAdd`]): while
    /// one is being undone, a new add of its drive, and a retry of its call with its key, are
    /// refused with [`ADD_UNDOING`], never answered with "That drive already holds a backup
    /// destination." or the add's stored `ok`.
    open_adds: Mutex<Vec<OpenAdd>>,
    /// The adds that made a new password and don't have their [`OpenAdd`] yet: from the
    /// password till their entry, or their failure ([`FreshAdd`]).
    fresh_adds: Arc<AtomicUsize>,
}

impl fmt::Debug for Backups {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Backups").finish_non_exhaustive()
    }
}

/// The parts [`Backups::new`] takes.
pub struct BackupParts {
    pub env: Env,
    pub shared: Shared,
    pub setup: Setup,
    pub states: Arc<StateRegistry>,
    pub clock: Arc<dyn Clock>,
    pub events: Arc<EventBus>,
    pub fp: Arc<FailPoints>,
}

/// Whether `caller` may start a backup or change the destinations, and see paths: `ui:*` and
/// `cli` (Appendix L).
pub(super) fn is_owner(caller: &CallerKind) -> bool {
    matches!(caller, CallerKind::Ui(_) | CallerKind::Cli)
}

/// The one destination of a run's `destinations`; none for a run of several.
fn only(destinations: &[String]) -> Option<&str> {
    match destinations {
        [one] => Some(one),
        _ => None,
    }
}

fn owner_only(caller: &CallerKind, trace_id: &str) -> Result<(), ErrorBody> {
    if is_owner(caller) {
        Ok(())
    } else {
        Err(ErrorBody::new(
            &codes::CALLER_NOT_ALLOWED,
            NOT_ALLOWED,
            trace_id,
        ))
    }
}

/// Whether `caller` may add a drive: the app (`ui:*`) only, so the recovery sheet reaches the
/// Backups panel and never a terminal an agent's shell may read (Appendix L). An agent gets
/// [`NOT_ALLOWED`], `lil` (`cli`) [`ADD_IN_PANEL`], both before any confirmation is asked.
fn panel_only(caller: &CallerKind, trace_id: &str) -> Result<(), ErrorBody> {
    match caller {
        CallerKind::Ui(_) => Ok(()),
        CallerKind::Cli => Err(ErrorBody::new(
            &codes::CALLER_NOT_ALLOWED,
            ADD_IN_PANEL,
            trace_id,
        )),
        _ => owner_only(caller, trace_id),
    }
}

/// The call of a `backup.destination_add`: its idempotency scope and key.
/// `idempotency.key_required` without a key.
fn add_call(ctx: &CallCtx) -> Result<CallKey, ErrorBody> {
    match &ctx.idem_key {
        Some(key) if !key.is_empty() => Ok((ctx.session.idem_scope(), key.clone())),
        _ => Err(ErrorBody::new(
            &codes::IDEMPOTENCY_KEY_REQUIRED,
            "Adding a backup drive changes things, so the call needs an idempotency key.",
            &ctx.trace_id,
        )),
    }
}

/// The refusal while a new drive a stopped core left marked is unresolved (Appendix L "The
/// recovery sheet"), by where this start's pass is with it: of `backup.destination_add`
/// (`adding`), or of a run or list that names it or has nothing else to use.
fn still_checking_message(label: &str, left: Left, adding: bool) -> String {
    match left {
        Left::Checking => {
            format!("LILITH is checking the backup drive {label}. Try again in a moment.")
        }
        Left::Away if adding => format!(
            "LILITH is still checking the backup drive {label}. Connect it before adding another \
             drive, or remove {label} in the Backups panel."
        ),
        Left::Away => format!(
            "LILITH is still checking the backup drive {label}. Connect it, or remove {label} in \
             the Backups panel."
        ),
        Left::Failed => format!(
            "LILITH couldn't read the backups on {label}. It tries again every minute, or you can \
             remove {label} in the Backups panel."
        ),
        Left::Unremoved => format!(
            "LILITH couldn't finish undoing the add of {label}. It tries again every minute, or \
             you can remove {label} in the Backups panel."
        ),
        // Never a refusal of [`Backups::still_checking`] (no record): only an add of the drive
        // they are on gets them, when they can't be finished first.
        Left::Remnants | Left::RemnantsAway => REMNANTS.to_string(),
        Left::Unreadable => LEFT_UNREADABLE.to_string(),
        Left::Held | Left::Unknown => format!(
            "LILITH is still checking the backup drive {label}. It tries again every minute, or \
             you can remove {label} in the Backups panel."
        ),
    }
}

/// The volume `guid` names among `volumes` (those connected now), if any: how an undo finds
/// the drive whose folders it removes, never by a mount path ([`Backups::undo`],
/// [`Backups::undo_left`]).
fn volume_here(volumes: &[Volume], guid: &str) -> Option<Volume> {
    volumes
        .iter()
        .find(|v| v.guid.eq_ignore_ascii_case(guid))
        .cloned()
}

/// What [`Backups::undo`] did with an add's folders on its drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Folders {
    /// Removed (or never made).
    Gone,
    /// Its drive isn't connected: nothing was removed, on any drive.
    Away,
    /// Its drive is here, but they couldn't all be removed.
    Stay,
}

/// Whether the drive destination `drive` is connected now, by its volume and marker
/// ([`drive::find`], never a letter); `None` (no record) is not.
fn drive_here(drive: Option<&drive::DriveRecord>, volumes: &[Volume]) -> bool {
    drive.is_some_and(|d| matches!(drive::find(d, volumes), Found::Here(_)))
}

/// `backup.destination_add`'s refusal when the drive it adds still holds folders of an earlier
/// add undone there ([`Left::Remnants`]) that can't be removed first, or whose removal waits
/// for its add's key ([`Backups::clear_remnants`]; Appendix L "The recovery sheet"). With no
/// record there is no card to remove it by, so its last sentence says what to do when the
/// retry never succeeds: a drive that can't be written, or a folder, the password entry or a
/// database something else holds.
const REMNANTS: &str = "LILITH is still finishing undoing an earlier add of a backup drive. It \
                        tries again every minute, so try again in a minute or two. If you \
                        keep seeing this, make sure the drive isn't write-protected, then \
                        restart this PC.";

/// `backup.destination_add`'s refusal of a retry with the key of an undone add whose key is
/// held and whose label no record gives (Appendix L "The recovery sheet").
const NOTHING_ADDED: &str = "Nothing was added. Add the backup drive again.";

/// The refusal for a new drive a stopped core left marked while the list of destinations
/// can't be read ([`Left::Unreadable`]; Appendix L "The recovery sheet").
const LEFT_UNREADABLE: &str =
    "LILITH couldn't read its list of backup drives. It tries again every minute.";

/// `backup.destination_add`'s refusal when this start couldn't read which new drives a stopped
/// core left marked (Appendix L "The recovery sheet").
const MARKS_UNREAD: &str = "LILITH couldn't read which backup drives it is still checking. Start \
                            LILITH again before adding a drive.";

/// `backup/reconnect`'s refusal when no connected volume holds the repository it names, or
/// any it could take (Appendix L "`lil backup`").
pub const RECONNECT_NOTHING_FOUND: &str =
    "No LILITH backups were found on a connected drive. Connect the backup drive, then try again.";
/// `backup/reconnect`'s `backup.wrong_password` (Appendix L "`lil backup`").
pub const RECONNECT_WRONG_PASSWORD: &str =
    "That password doesn't open these backups. Nothing was changed.";
/// `backup/reconnect`'s `backup.password_differs` (Appendix D; Appendix L "`lil backup`").
pub const RECONNECT_PASSWORD_DIFFERS: &str = "These backups use another password than \
    LILITH's other backups on this PC, and LILITH keeps one password for all of them. Nothing \
    was changed.";
/// `backup/reconnect`'s `backup.wrong_password` for a password without a recovery sheet's
/// shape, refused before restic runs (Appendix L).
pub const RECONNECT_NOT_A_SHEET_PASSWORD: &str = "That isn't a recovery sheet's password, which \
    has 52 letters and digits in groups of four. Nothing was changed.";
/// `backup/add`'s, and `backup/reconnect`'s, refusal of a drive that holds a destination here
/// already (Appendix L).
const DRIVE_TAKEN: &str = "That drive already holds a backup destination.";
/// `backup.busy` for a retry of an add that made the password with its key while its answer
/// isn't settled yet (its sheet not yet acknowledged by the app that asked; Appendix L "The
/// recovery sheet").
const ADD_SETTLING: &str = "A backup drive is still being added. Try again in a moment.";
/// `backup.busy` for an add of a drive whose last add is being undone, and for a retry of that
/// add with its key (Appendix L "The recovery sheet").
const ADD_UNDOING: &str =
    "LILITH is still undoing the last add on that drive. Try again in a moment.";
/// `state.unavailable` for a retry with its key of any stored `backup.destination_add` in a
/// workspace opened while the new drives' marks couldn't be read ([`Backups::refuse_replay`];
/// Appendix L "The recovery sheet").
const KEYS_UNKNOWN: &str = "LILITH can't tell yet whether that backup drive was added. Check the \
                            Backups panel before you add it again.";
/// `backup.busy` for any add (at its ask, and in its body), `backup/reconnectable` and
/// `backup/reconnect` while an add that made the password waits for its sheet to be
/// acknowledged (Appendix L "The recovery sheet").
pub const SHEET_WAITING: &str = "LILITH is waiting for the recovery sheet of the drive you just \
                                 added to be shown. Try again once it's on screen.";

/// `backup/sheet_shown`'s `caller.not_allowed`: from any session but the one that got the
/// add's answer (Appendix L "The recovery sheet").
pub const SHEET_NOT_YOURS: &str =
    "Only the app that asked to add this backup drive can confirm its recovery sheet.";
/// `backup/sheet_shown`'s `params.invalid`: no add that made the password has that id
/// (Appendix L "The recovery sheet").
pub const SHEET_UNKNOWN: &str = "LILITH isn't adding that backup drive.";
/// `backup/add_state`'s `caller.not_allowed`: a session that isn't LILITH's app or `lil`, or
/// doesn't share `backups.v1` (Appendix L "The recovery sheet").
pub const ADD_STATE_NOT_ALLOWED: &str =
    "Only LILITH's apps and lil can ask whether a backup drive was added.";

/// A reconnected drive's label: its volume's, else [`DEFAULT_LABEL`].
fn volume_label(volume: &Volume) -> String {
    Some(volume.label.trim().to_string())
        .filter(|l| records::valid_label(l))
        .unwrap_or_else(|| DEFAULT_LABEL.to_string())
}

/// `backup.destination_remove`'s refusal when the remove of `label` can't be recorded for a
/// later start (Appendix L "The recovery sheet").
fn remove_unrecorded(label: &str) -> String {
    format!("LILITH couldn't record the remove of {label}, so nothing was removed. Try again.")
}

fn invalid(message: impl Into<String>, trace_id: &str) -> ErrorBody {
    ErrorBody::new(&codes::PARAMS_INVALID, message, trace_id)
}

/// What a backup or integrity tool answers when a state database fails it (Appendix L
/// "Tools"): plain words, never the database's own error, which may name a path or be SQLite's.
pub const STATE_UNREAD: &str = "LILITH couldn't read what it knows about backups. Try again; if it keeps failing, run lil doctor.";

/// `state.unavailable` with [`STATE_UNREAD`] for a state database's error `e`; the log gets
/// only its kind.
pub(super) fn state_error(e: &StateError, trace_id: &str) -> ErrorBody {
    tracing::warn!(
        answered = true,
        kind = e.kind(),
        "a state database failed a backup or integrity tool"
    );
    ErrorBody::new(&codes::STATE_UNAVAILABLE, STATE_UNREAD, trace_id)
}

/// The code `code` names, `backup.tool` for one this build doesn't know.
fn spec_of(code: &str) -> &'static CodeSpec {
    codes::ALL
        .iter()
        .copied()
        .find(|s| s.code == code)
        .unwrap_or(&codes::BACKUP_TOOL)
}

/// Runs `f` off the async threads.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(f)
        .await
        .expect("a blocking backup step panicked")
}

/// A destination's record as `suite.toml` holds it, with its id (Appendix L).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RecordView {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub created: String,
    pub repo_id: String,
    pub volume_guid: String,
    pub marker: String,
    pub path: String,
    /// As `backup.status`'s `checking` ([`crate::backup::status::DestinationStatus`]).
    pub checking: bool,
}

impl From<&Record> for RecordView {
    fn from(r: &Record) -> RecordView {
        RecordView {
            id: r.id.clone(),
            kind: KIND_DRIVE.to_string(),
            label: r.label.clone(),
            created: r.created.clone(),
            repo_id: r.repo_id.clone(),
            volume_guid: r.volume_guid.clone(),
            marker: r.marker.clone(),
            path: r.path.clone(),
            checking: false,
        }
    }
}

/// A drive that could be a destination (`backup.destinations`' `candidates`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CandidateView {
    pub volume_guid: String,
    /// Its current mount path.
    pub root: String,
    /// Its volume label, `""` when it has none.
    pub label: String,
    pub free_bytes: u64,
    /// `same_disk`, `synced`, `no_room` or `not_fixed_or_removable`; `null` when it can hold
    /// backups.
    pub why_not: Option<String>,
    /// The sync program, with `synced` only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// It holds LILITH backups no destination here names ([`unnamed`]): the panel says
    /// `lil backup reconnect` takes them back.
    pub has_backups: bool,
}

/// The destination here, hidden ones included, that names the repository of `marker` (its
/// `id` and `repo_id`), if any: a repository none names is one `lil backup reconnect` can
/// take back ([`Backups::offered`]).
fn named_by<'a>(records: &'a [Record], marker: &Marker) -> Option<&'a Record> {
    records
        .iter()
        .find(|r| r.marker == marker.id && r.repo_id == marker.repo_id)
}

/// Whether `markers` (one volume's repositories) hold one no destination of `records` names.
fn unnamed(records: &[Record], markers: &[Marker]) -> bool {
    markers.iter().any(|m| named_by(records, m).is_none())
}

#[derive(Debug, Serialize, JsonSchema)]
struct DestinationsResult {
    destinations: Vec<RecordView>,
    candidates: Vec<CandidateView>,
}

/// One backup in `backup.list` (no path).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct BackupRow {
    pub id: String,
    /// RFC 3339 in UTC.
    pub time: String,
    /// The workspace it holds, from its `ws-<id>` tag.
    pub workspace: Option<String>,
    pub tags: Vec<String>,
    pub files: Option<u64>,
    pub bytes: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct ListResult {
    destination: String,
    backups: Vec<Listed<BackupRow>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct RunSubmitted {
    job: JobSummary,
}

/// One destination's part of `backup.run`'s job result (no path).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RunRow {
    pub destination: String,
    pub outcome: RunOutcome,
    pub code: Option<String>,
    pub backup_id: Option<String>,
    pub bytes_added: Option<u64>,
    pub partial_count: u64,
    pub ms: u64,
}

impl From<&RunResult> for RunRow {
    fn from(r: &RunResult) -> RunRow {
        RunRow {
            destination: r.destination.clone(),
            outcome: r.outcome,
            code: r.code.clone(),
            backup_id: r.backup_id.clone(),
            bytes_added: r.bytes_added,
            partial_count: r.partial_count,
            ms: r.ms,
        }
    }
}

/// The recovery sheet (Appendix L). `Debug` never shows it.
#[derive(Serialize, JsonSchema)]
struct RecoverySheet {
    /// The 52 characters in 13 groups of 4.
    password: String,
    text: String,
}

impl fmt::Debug for RecoverySheet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RecoverySheet(<redacted>)")
    }
}

/// `Debug` shows the record and never the sheet ([`RecoverySheet`]'s own `Debug`).
#[derive(Debug, Serialize, JsonSchema)]
struct AddResult {
    destination: RecordView,
    /// Only to the call that made the password; `null` in the stored outcome.
    recovery_sheet: Option<RecoverySheet>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct RemoveResult {
    id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListArgs {
    destination: String,
    #[serde(default)]
    cursor: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RunArgs {
    /// One destination; when absent, every destination in `suite.toml`'s order, without those
    /// whose drive is unplugged while another is here.
    #[serde(default)]
    destination: Option<String>,
    /// `manual`, the default (the only tag a run takes).
    #[serde(default)]
    tag: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AddArgs {
    /// `drive`.
    kind: String,
    /// The drive's volume GUID, `{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}`.
    volume_guid: String,
    /// 1 to 64 characters; the volume's label when absent, else "Backup drive".
    #[serde(default)]
    label: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RemoveArgs {
    id: String,
}

impl Backups {
    pub fn new(parts: BackupParts) -> Arc<Backups> {
        Arc::new_cyclic(|me| Backups {
            me: me.clone(),
            env: parts.env,
            shared: parts.shared,
            setup: parts.setup,
            states: parts.states,
            clock: parts.clock,
            events: parts.events,
            fp: parts.fp,
            slot: Mutex::new(None),
            changing: Arc::new(tokio::sync::Mutex::new(())),
            changes: OnceLock::new(),
            needed: Mutex::new(Vec::new()),
            restoring: Mutex::new(None),
            unseen_hidden: Mutex::new(Vec::new()),
            unseen_left: Mutex::new(Vec::new()),
            marks_unread: AtomicBool::new(false),
            left_out: FailureLatch::default(),
            held_keys: Mutex::new(Vec::new()),
            blind: Mutex::new(Vec::new()),
            away_here: Mutex::new(Vec::new()),
            passwords_left: Mutex::new(Vec::new()),
            settled_sheets: Mutex::new(std::collections::HashMap::new()),
            open_adds: Mutex::new(Vec::new()),
            fresh_adds: Arc::new(AtomicUsize::new(0)),
        })
    }

    fn now(&self) -> i64 {
        self.clock
            .utc_now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<RunSlot>> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The destinations `backup.run`, `backup.list` and `backup.restore` take: all but those
    /// marked as unseen (`unseen_hidden`).
    fn records(&self, trace_id: &str) -> Result<Vec<Record>, ErrorBody> {
        let mut records = self.all_records(trace_id)?;
        let hidden = self.hidden();
        records.retain(|r| !hidden.contains(&r.id));
        Ok(records)
    }

    /// The destinations `backup.destinations`, `backup.status` and `backup.destination_remove`
    /// show, each with whether it is `checking`: all but a drive being added whose sheet isn't
    /// acknowledged yet. One a stopped core left marked is shown as `checking` till this
    /// start's pass undoes or keeps it.
    fn shown(&self, trace_id: &str) -> Result<Vec<(Record, bool)>, ErrorBody> {
        Ok(self.visible(self.all_records(trace_id)?))
    }

    /// Of `records`, the ones [`Self::shown`] shows, each with whether it is checking.
    fn visible(&self, records: Vec<Record>) -> Vec<(Record, bool)> {
        let (hidden, left) = (self.hidden(), self.left());
        records
            .into_iter()
            .filter_map(|r| {
                let checking = left.iter().any(|(id, _)| *id == r.id);
                (checking || !hidden.contains(&r.id)).then_some((r, checking))
            })
            .collect()
    }

    /// Where a background failure of the backups is reported (QA-106): the core's own place, as
    /// a backup drive belongs to no workspace.
    fn diagnostics(&self) -> PlacedSink {
        self.events
            .diagnostics_sink()
            .at(PlaceComponent::Process, CORE_PROCESS)
    }

    /// Every destination in `suite.toml`, hidden ones too: for the checks of a drive's and an
    /// id's identity.
    fn all_records(&self, trace_id: &str) -> Result<Vec<Record>, ErrorBody> {
        self.all_listed(trace_id).map(|(records, _)| records)
    }

    /// [`Self::all_records`], with the ids of the drives whose entry there isn't valid
    /// ([`records::read_all`]).
    fn all_listed(&self, trace_id: &str) -> Result<(Vec<Record>, Vec<String>), ErrorBody> {
        let (records, left_out) = records::load_all(&self.env).map_err(|e| e.to_error(trace_id))?;
        let path = self.env.suite_toml_to_read();
        let diagnostics = self.diagnostics().file(&path.to_string_lossy());
        let op = Op::of("backup.read_destinations");
        if left_out.is_empty() {
            self.left_out.succeeded();
            diagnostics.passed(&codes::STORE_FILE_UNUSABLE, op);
        } else if self.left_out.failed() {
            tracing::warn!(
                count = left_out.len(),
                "suite.toml: backup destination records aren't valid, so they are left out"
            );
            diagnostics.report(
                &codes::STORE_FILE_UNUSABLE,
                op,
                "A backup drive's entry in suite.toml isn't valid, so the drive isn't listed.",
                json!({"destinations": &left_out}),
            );
        }
        Ok((records, left_out))
    }

    fn hidden(&self) -> Vec<String> {
        self.unseen_hidden
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn left(&self) -> Vec<(String, Left)> {
        self.unseen_left
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Records where this start's pass is with the left drive `id`.
    fn set_left(&self, id: &str, now: Left) {
        let mut left = self
            .unseen_left
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = left.iter_mut().find(|(l, _)| l == id) {
            entry.1 = now;
        }
    }

    /// Keeps the destination `id` from runs, lists and restores till it is unhidden
    /// ([`Backups::records`]), and from everything else unless a stopped core left it
    /// ([`Backups::shown`]).
    fn hide(&self, id: &str) {
        let mut hidden = self
            .unseen_hidden
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !hidden.iter().any(|h| h == id) {
            hidden.push(id.to_string());
        }
    }

    async fn volumes(&self) -> Vec<Volume> {
        let volumes = self.setup.facts.volumes.clone();
        blocking(move || volumes()).await
    }

    /// Each destination with what runs learned, the newest backup of `workspace` to it (with
    /// none, of any workspace), and whether its drive is here now; a drive found here is
    /// recorded as seen. And the last such backup to the drives whose entry isn't valid.
    async fn known(
        &self,
        workspace: Option<&str>,
        trace_id: &str,
    ) -> Result<(Vec<Known>, LastBackup), ErrorBody> {
        let (records, damaged) = self.all_listed(trace_id)?;
        let records = self.visible(records);
        let volumes = self.volumes().await;
        let db = self.states.suite();
        let now = self.now();
        let mut known = Vec::with_capacity(records.len());
        for (record, checking) in records {
            let found = drive::find(&record.drive(), &volumes);
            let seen = matches!(found, Found::Here(_));
            let away = drive::away(&record.drive(), &found, &volumes);
            let backups_missing = drive::backups_missing(&record.drive(), &found, &volumes);
            if seen {
                if let Err(e) = records::set_seen(db, &record.id, now).await {
                    tracing::warn!(destination = %record.id, kind = e.kind(), "the backup drive's last sighting can't be recorded");
                    let diagnostics = self.diagnostics();
                    diagnostics.report(
                        &codes::CORE_RECORD_FAILED,
                        Op::new("backup.record_seen", &record.id),
                        "When a backup drive was last connected couldn't be written down.",
                        json!({"destination": record.id, "error": e.kind()}),
                    );
                } else {
                    self.diagnostics().passed(
                        &codes::CORE_RECORD_FAILED,
                        Op::new("backup.record_seen", &record.id),
                    );
                }
            }
            let learned = records::learned(db, &record.id)
                .await
                .map_err(|e| state_error(&e, trace_id))?;
            let workspace_ok = match workspace {
                Some(ws) => records::workspace_ok(db, &record.id, ws)
                    .await
                    .map_err(|e| state_error(&e, trace_id))?,
                None => learned.last_ok,
            };
            known.push(Known {
                record,
                learned,
                seen,
                away,
                backups_missing,
                checking,
                workspace_ok,
            });
        }
        let damaged = records::last_backup(db, &damaged, workspace)
            .await
            .map_err(|e| state_error(&e, trace_id))?;
        Ok((known, damaged))
    }

    /// The status of `workspace`'s backups (with none, of any workspace's: module docs of
    /// [`status`]), with paths for a caller that may see them.
    pub(crate) async fn status(
        &self,
        workspace: Option<&str>,
        paths: bool,
        trace_id: &str,
    ) -> Result<Status, ErrorBody> {
        let (known, damaged) = self.known(workspace, trace_id).await?;
        let running = self.slot().as_ref().map(|s| s.running.clone());
        Ok(status::status(
            &known,
            damaged,
            running.as_ref(),
            self.now(),
            paths,
        ))
    }

    /// `backup_changed` on `backups`, with the status as an agent with no workspace gets it
    /// (every subscriber gets the one event, whatever its workspace; an app reads its own
    /// workspace's line with `backup.status` on each): about `destination`
    /// (an id, never a label or path), in `phase` when a run reports one for it, of the run of
    /// `job`.
    /// Sent before this returns, after every change queued before it.
    async fn changed(&self, destination: Option<&str>, phase: Option<Phase>, job: Option<&str>) {
        let (sent, heard) = tokio::sync::oneshot::channel();
        let running = self.slot().as_ref().map(|s| s.running.clone());
        self.queue_change(destination, phase, job, running, Some(sent));
        // A sender gone (the core stopping) tells nothing more: nothing to wait for.
        let _ = heard.await;
    }

    /// [`Backups::changed`] for a run's end, once its slot was released: queued with no run
    /// out, so its state and line are the ones the run left, read when it is sent from what the
    /// runs recorded, never from the slot, which a run started since may hold by then.
    async fn ended(&self, destination: Option<&str>, job: Option<&str>) {
        let (sent, heard) = tokio::sync::oneshot::channel();
        self.queue_change(destination, None, job, None, Some(sent));
        // A sender gone (the core stopping) tells nothing more: nothing to wait for.
        let _ = heard.await;
    }

    /// Waits while the fail point `name` errs, for at most [`SUBMITTED_HOLD`], then goes on: a
    /// test holds the core there (an armed action that always errs never stalls it). A hold
    /// that runs out says so ([`FailPoints::hold_ran_out`]).
    async fn held_at(&self, name: &str) {
        let released = tokio::time::timeout(SUBMITTED_HOLD, async {
            while self.fp.hit(name).is_err() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await;
        if released.is_err() {
            self.fp.hold_ran_out(name);
        }
    }

    /// Queues a `backup_changed` for the task that sends them, in the order queued, with
    /// `running`, the run out now (module docs, "Sending the changes"). Never waits.
    fn queue_change(
        &self,
        destination: Option<&str>,
        phase: Option<Phase>,
        job: Option<&str>,
        running: Option<Running>,
        sent: Option<tokio::sync::oneshot::Sender<()>>,
    ) {
        let queue = self.changes.get_or_init(|| {
            let (queue, mut queued) = tokio::sync::mpsc::unbounded_channel::<Change>();
            let me = self.me.clone();
            let rt = tokio::runtime::Handle::current();
            let sink = self.events.diagnostics_sink();
            spawn_watched(&rt, sink, "backup.send_changes", async move {
                while let Some(c) = queued.recv().await {
                    let Some(backups) = me.upgrade() else {
                        break;
                    };
                    backups
                        .send_changed(
                            c.destination.as_deref(),
                            c.phase,
                            c.job.as_deref(),
                            c.running.as_ref(),
                        )
                        .await;
                    drop(backups);
                    if let Some(sent) = c.sent {
                        let _ = sent.send(());
                    }
                }
            });
            queue
        });
        let _ = queue.send(Change {
            destination: destination.map(str::to_string),
            phase,
            job: job.map(str::to_string),
            running,
            sent,
        });
    }

    /// The run of `token` is the job `job`: `backup_changed` about its first destination
    /// getting ready, once, from whichever comes first, the call that submitted the job or the
    /// job once it has the lock. So a run's first change names its job, and comes before its
    /// others.
    fn announce(&self, token: u64, job: &str) {
        let mut slot = self.slot();
        self.announce_in(&mut slot, token, job);
    }

    /// [`Backups::announce`], with the slot held: a run's changes are queued under it, so in
    /// the order its slot saw them.
    fn announce_in(&self, slot: &mut Option<RunSlot>, token: u64, job: &str) {
        let Some(s) = slot
            .as_mut()
            .filter(|s| s.token == token && s.job.is_none())
        else {
            return;
        };
        s.job = Some(job.to_string());
        let (first, running) = (s.first.clone(), s.running.clone());
        self.queue_change(
            Some(&first),
            Some(Phase::Staging),
            Some(job),
            Some(running),
            None,
        );
    }

    /// Makes and publishes one `backup_changed`: the sending task's.
    async fn send_changed(
        &self,
        destination: Option<&str>,
        phase: Option<Phase>,
        job: Option<&str>,
        running: Option<&Running>,
    ) {
        match self.known(None, "").await {
            Ok((known, damaged)) => {
                let s = status::status(&known, damaged, running, self.now(), false);
                self.events.publish(
                    TOPIC,
                    json!({
                        "kind": "backup_changed",
                        "state": s.state,
                        "line": s.line,
                        "destination": destination,
                        "phase": phase.map(Phase::as_str),
                        "job": job,
                    }),
                );
                self.diagnostics()
                    .passed(&codes::CORE_UPKEEP_FAILED, Op::of("backup.send_changed"));
            }
            Err(e) => {
                tracing::warn!(code = %e.code, "backup_changed couldn't be sent: the status can't be read");
                let diagnostics = self.diagnostics();
                diagnostics.report(
                    &codes::CORE_UPKEEP_FAILED,
                    Op::of("backup.send_changed"),
                    "A change of the backups couldn't be told to the apps, because what LILITH knows about them couldn't be read.",
                    json!({"code": e.code}),
                );
            }
        }
    }

    /// Whether an add of the drive `volume_guid` that made the password is being undone
    /// ([`Backups::open_adds`]).
    /// `backup.busy` with [`SHEET_WAITING`] while an add that made the password is unsettled:
    /// from its new password till its sheet is acknowledged or its undo begins. Its own retry
    /// is refused before this ([`Backups::refuse_replay`]), and an add of its drive while it
    /// is undone after ([`ADD_UNDOING`]).
    fn sheet_wait(&self, trace_id: &str) -> Option<ErrorBody> {
        let waiting = self.fresh_adds.load(Ordering::SeqCst) > 0
            || self
                .open_adds
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .any(|a| {
                    !a.undoing()
                        && matches!(*a.ack.state(), Ack::Waiting | Ack::Clearing | Ack::Unknown)
                });
        waiting.then(|| ErrorBody::new(&codes::BACKUP_BUSY, SHEET_WAITING, trace_id))
    }

    fn undoing_on(&self, volume_guid: &str) -> bool {
        self.open_adds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|a| a.volume_guid.eq_ignore_ascii_case(volume_guid) && a.undoing())
    }

    /// A run that is out holds the lock, or a submitted one waits for its job; or a restore
    /// holds it.
    fn busy_now(&self) -> bool {
        self.slot().is_some() || self.shared.lock.is_held()
    }

    /// `backup.busy` for a call that finds a run or a restore out, in the words of the one out
    /// (Appendix L).
    fn busy(&self, trace_id: &str) -> ErrorBody {
        ErrorBody::new(
            &codes::BACKUP_BUSY,
            self.shared.lock.busy_message(),
            trace_id,
        )
    }

    /// `backup.busy` for a restore: another restore's words, or a run's (Appendix L).
    fn restore_busy(&self, trace_id: &str) -> ErrorBody {
        let message = if self.shared.lock.reconnecting() {
            backup_run::RECONNECT_BUSY_MESSAGE
        } else if self.shared.lock.restoring() {
            backup_run::RESTORE_BUSY_MESSAGE
        } else {
            backup_run::RUN_BUSY_FOR_RESTORE_MESSAGE
        };
        ErrorBody::new(&codes::BACKUP_BUSY, message, trace_id)
    }

    // -----------------------------------------------------------------------------------------
    // backup.destinations
    // -----------------------------------------------------------------------------------------

    /// What a destination must not share, and must have room for: `workspace` (its folder and
    /// local data folder), or with none the local data folder. `needed` is the bytes a backup
    /// would read, when they were measured already; else they are measured (a walk of the
    /// workspace) and given back as well.
    async fn protected(&self, workspace: Option<&WorkspaceRef>, needed: Option<u64>) -> Protected {
        let env = self.env.clone();
        let facts = self.setup.facts.clone();
        let workspace = workspace.map(|ws| {
            let local = env.workspace_local_dir_for(&ws.path, &ws.id).ok();
            (ws.path.clone(), local)
        });
        blocking(move || {
            let folder = workspace
                .as_ref()
                .map_or_else(|| env.local_dir(), |(root, _)| root.clone());
            let (location, disks) = (facts.protected)(&folder);
            let needed_bytes = needed.unwrap_or_else(|| {
                stage::backed_up_bytes(
                    &env,
                    workspace
                        .as_ref()
                        .map(|(root, local)| (root.as_path(), local.as_deref())),
                )
            });
            Protected {
                location,
                disks,
                needed_bytes,
            }
        })
        .await
    }

    /// The bytes measured for the add `call`, if any.
    fn needed_for(&self, call: Option<&CallKey>, take: bool) -> Option<u64> {
        let call = call?;
        let mut kept = self.needed.lock().unwrap_or_else(PoisonError::into_inner);
        let at = kept.iter().position(|(c, _)| c == call)?;
        let bytes = kept[at].1;
        if take {
            kept.remove(at);
        }
        Some(bytes)
    }

    fn keep_needed(&self, call: Option<&CallKey>, bytes: u64) {
        let Some(call) = call else { return };
        let mut kept = self.needed.lock().unwrap_or_else(PoisonError::into_inner);
        kept.retain(|(c, _)| c != call);
        if kept.len() >= NEEDED_KEPT {
            kept.remove(0);
        }
        kept.push((call.clone(), bytes));
    }

    async fn destinations(
        &self,
        workspace: Option<&WorkspaceRef>,
        trace_id: &str,
    ) -> Result<DestinationsResult, ErrorBody> {
        let records = self.shown(trace_id)?;
        let volumes = self.volumes().await;
        let protected = self.protected(workspace, None).await;
        let all = self.all_records(trace_id)?;
        let taken: Vec<_> = all.iter().map(Record::drive).collect();
        let synced_by = self.setup.facts.synced_by.clone();
        // With, for each, whether it holds backups no destination here names.
        let candidates = blocking(move || {
            drive::candidates(&protected, &taken, &volumes, |p: &Path| synced_by(p))
                .into_iter()
                .map(|c| {
                    let held = unnamed(&all, &drive::repositories_on(&c.volume));
                    (c, held)
                })
                .collect::<Vec<_>>()
        })
        .await;
        Ok(DestinationsResult {
            destinations: records
                .iter()
                .map(|(r, checking)| RecordView {
                    checking: *checking,
                    ..RecordView::from(r)
                })
                .collect(),
            candidates: candidates
                .into_iter()
                .map(|(c, has_backups)| CandidateView {
                    volume_guid: c.volume.guid.clone(),
                    root: c.volume.root.display().to_string(),
                    label: c.volume.label.clone(),
                    free_bytes: c.volume.free_bytes,
                    why_not: c.why_not.as_ref().map(|w| w.code().to_string()),
                    provider: match &c.why_not {
                        Some(WhyNot::Synced(p)) => Some(p.name().to_string()),
                        _ => None,
                    },
                    has_backups,
                })
                .collect(),
        })
    }

    // -----------------------------------------------------------------------------------------
    // backup.list
    // -----------------------------------------------------------------------------------------

    async fn list(&self, args: ListArgs, trace_id: &str) -> Result<ListResult, ErrorBody> {
        let skip = offset_of(args.cursor.as_deref(), "backup.list", trace_id)?;
        if let Some(refused) = self.still_checking(Some(&args.destination), false, trace_id) {
            return Err(refused);
        }
        let Some(record) = self
            .records(trace_id)?
            .into_iter()
            .find(|r| r.id == args.destination)
        else {
            return Err(invalid(records::NO_SUCH_DRIVE, trace_id));
        };
        // A run holds the lock through its retention, prune and check, whose restic lock a list
        // would meet (exit code 11), unlock and meet again: it waits for the run instead.
        if self.busy_now() {
            return Err(self.busy(trace_id));
        }
        let volumes = self.volumes().await;
        let repo = repo_here(&record, &volumes, trace_id)?;
        if !matches!(self.shared.secrets.get(&entry(&record.id)), Ok(Some(_))) {
            return Err(ErrorBody::new(
                &codes::BACKUP_WRONG_PASSWORD,
                backup_run::wrong_password_message(&record.label),
                trace_id,
            ));
        }
        let operation = self.shared.operations.open(&record.id, None);
        let restic = self.restic(RepoAddr::Folder(repo), &record.id, &operation);
        let looked = self.looked(&record, trace_id);
        let (failed, found) = blocking(move || {
            let mut found = Vec::new();
            let outcome = restic.run_unlocking(&["snapshots"], |m| {
                if let Message::Snapshots(s) = m {
                    found = s;
                }
            });
            (looked.error(outcome), found)
        })
        .await;
        drop(operation);
        if let Some(e) = failed {
            return Err(e);
        }
        let mut rows: Vec<(i64, BackupRow)> = found
            .into_iter()
            .map(|s| {
                let utc = s.time_utc();
                let row = BackupRow {
                    id: s.id.clone(),
                    time: utc.map_or_else(|| s.time.clone(), lil_schema::time::rfc3339),
                    workspace: s
                        .tags
                        .iter()
                        .find_map(|t| t.strip_prefix("ws-"))
                        .map(str::to_string),
                    tags: s.tags.clone(),
                    files: s.summary.as_ref().map(|x| x.total_files_processed),
                    bytes: s.summary.as_ref().map(|x| x.total_bytes_processed),
                };
                (utc.unwrap_or(i64::MIN), row)
            })
            .collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.0));
        let (backups, next_cursor) = offset_page(
            rows.into_iter().map(|(_, row)| row).collect(),
            skip,
            &["id", "time"],
        );
        Ok(ListResult {
            destination: record.id,
            backups,
            next_cursor,
        })
    }

    fn restic(&self, repo: RepoAddr, id: &str, operation: &secret::Operation) -> Restic {
        Restic::new(
            self.setup.restic_exe.clone(),
            self.setup.restic_pin.clone(),
            repo,
            self.env.local_dir().join("cache").join("restic"),
            restic::password_command(&self.setup.lil_exe, id),
            self.setup.restic_env.clone(),
            operation,
        )
        .within(self.setup.restic_within)
    }

    /// [`Looked`] for a call to `record`'s repository.
    fn looked(&self, record: &Record, trace_id: &str) -> Looked {
        Looked {
            facts: self.setup.facts.clone(),
            record: record.clone(),
            trace_id: trace_id.to_string(),
        }
    }

    /// [`Backups::restic`] for a `snapshots` probe: each of its restic calls runs within
    /// [`restic::PROBE_LIMIT`], so one that unlocks a stale lock (`snapshots`, `unlock`,
    /// `snapshots` once more) may take up to three times that (Appendix L).
    fn probe(&self, repo: RepoAddr, id: &str, operation: &secret::Operation) -> Restic {
        self.restic(repo, id, operation)
            .within(restic::PROBE_LIMIT.min(self.setup.restic_within))
    }

    // -----------------------------------------------------------------------------------------
    // backup.destination_remove
    // -----------------------------------------------------------------------------------------

    fn plan_remove(
        &self,
        caller: &CallerKind,
        id: &str,
        trace_id: &str,
    ) -> Result<Record, ErrorBody> {
        owner_only(caller, trace_id)?;
        if self.busy_now() {
            return Err(self.busy(trace_id));
        }
        // A drive a stopped core left marked is shown, and can be removed.
        self.shown(trace_id)?
            .into_iter()
            .map(|(r, _)| r)
            .find(|r| r.id == id)
            .ok_or_else(|| invalid(records::NO_SUCH_DRIVE, trace_id))
    }

    async fn remove(
        &self,
        ctx: &CallCtx,
        args: RemoveArgs,
    ) -> Result<(RemoveResult, String), ErrorBody> {
        let trace = ctx.trace_id.as_str();
        let record = self.plan_remove(&ctx.session.caller, &args.id, trace)?;
        // A test learns here that the remove is about to wait for the destinations' lock; an
        // error changes nothing.
        let _ = self.fp.hit("backup.before_remove_lock");
        let _changing = self.changing.lock().await;
        // Held while the record goes, so no run starts meanwhile.
        let guard = {
            let slot = self.slot();
            if slot.is_some() {
                return Err(self.busy(trace));
            }
            self.shared
                .lock
                .try_take()
                .ok_or_else(|| self.busy(trace))?
        };
        // A mark a stopped core left for it (or one that can't be read) is flagged first, so a
        // later start never touches its drive, even when the mark can't be cleared below; if
        // even that can't be written, nothing is removed. With no mark, nothing is written.
        // Errors as their kind ([`StateError::kind`]; `io` for a fail point), never their text.
        let marked = match self.fp.hit("backup.unseen_read") {
            Ok(()) => records::unseen(self.states.suite())
                .await
                .map_err(|e| e.kind()),
            Err(_) => Err("io"),
        }
        .map(|marks| marks.into_iter().find(|m| m.id == record.id));
        let flagged = match (&marked, self.fp.hit("backup.unseen_flag")) {
            (Ok(None), _) => Ok(()),
            (_, Ok(())) => records::flag_removed(self.states.suite(), &record.id)
                .await
                .map_err(|e| e.kind()),
            (_, Err(_)) => Err("io"),
        };
        if let Err(e) = flagged {
            tracing::error!(answered = true, destination = %record.id, kind = e, "a backup drive's remove can't be recorded; nothing is removed");
            return Err(ErrorBody::new(
                &codes::STATE_UNAVAILABLE,
                remove_unrecorded(&record.label),
                trace,
            ));
        }
        let removed = records::remove(&self.env, &record.id, &self.fp)
            .await
            .map_err(|e| e.to_error(trace))?;
        if !removed {
            return Err(invalid(
                "That backup drive isn't set up here any more.",
                trace,
            ));
        }
        self.remove_password(&record.id);
        // Nothing of an add of this drive is left to undo, nor its mark to record.
        self.add_undone(&record.id);
        self.mark_flagged(&record.id);
        // A mark a stopped core left for it goes too, its drive left as it is; one whose add's
        // key isn't released yet stays, flagged, for the start that releases it.
        match marked {
            Ok(Some(mark)) if mark.key_released => self.forget_unseen(&record.id).await,
            _ => self.unhide(&record.id),
        }
        drop(guard);
        tracing::info!(destination = %record.id, "a backup drive was removed; its backups stay on it");
        self.changed(Some(&record.id), None, None).await;
        let summary = format!(
            "{} is no longer a backup drive; its backups stay on it.",
            record.label
        );
        Ok((RemoveResult { id: record.id }, summary))
    }
}

/// `backup.destination_add`'s `backup.tool` when restic made the backups on `label` but didn't
/// say which (Appendix L "restic's exit codes").
fn no_repo_id(label: &str) -> String {
    format!("The backup tool didn't say which backups it set up on {label}, so it wasn't added.")
}

/// The repository folder of `record` on the mounted `volumes`.
///
/// # Errors
/// `backup.destination_missing`: the drive isn't here with its backups.
fn repo_here(record: &Record, volumes: &[Volume], trace_id: &str) -> Result<PathBuf, ErrorBody> {
    match drive::find(&record.drive(), volumes) {
        Found::Here(repo) => Ok(repo),
        found => {
            let missing = drive::missing(&record.drive(), &found, volumes);
            Err(missing_error(&record.label, missing, trace_id))
        }
    }
}

/// `backup.destination_missing` for the drive `label`, whose backups are `missing` so.
fn missing_error(label: &str, missing: Missing, trace_id: &str) -> ErrorBody {
    ErrorBody::new(
        &codes::BACKUP_DESTINATION_MISSING,
        backup_run::missing_message(label, missing),
        trace_id,
    )
}

/// What the words of a failed restic call to a destination's repository need: [`Looked::error`].
struct Looked {
    facts: backup_run::Facts,
    record: Record,
    trace_id: String,
}

impl Looked {
    /// [`restic_error`], save that where restic finds no repository a new look at the volumes says
    /// why. It reads the drive: off the async threads.
    fn error(&self, outcome: restic::Outcome) -> Option<ErrorBody> {
        let label = &self.record.label;
        if outcome != restic::Outcome::NoRepo {
            return restic_error(outcome, label, &self.trace_id);
        }
        let missing = backup_run::look(&self.facts, &self.record);
        Some(missing_error(label, missing, &self.trace_id))
    }
}

/// The error a restic call's `outcome` is, if it is one (Appendix L "restic's exit codes"). A
/// call to a destination's own repository goes by [`Looked::error`].
fn restic_error(outcome: restic::Outcome, label: &str, trace_id: &str) -> Option<ErrorBody> {
    let (spec, message) = match outcome {
        restic::Outcome::Ok => return None,
        restic::Outcome::NoRepo => return Some(missing_error(label, Missing::Away, trace_id)),
        restic::Outcome::WrongPassword => (
            &codes::BACKUP_WRONG_PASSWORD,
            backup_run::wrong_password_message(label),
        ),
        // A cancel nothing here asked for, exit code 3 where nothing is partial, or a lock
        // where nothing unlocks: each a failure (`restic::Failure::of`).
        other => {
            return restic::Failure::of(other).map(|f| backup_run::tool_error(&f, label, trace_id));
        }
    };
    Some(ErrorBody::new(spec, message, trace_id))
}

/// `store.io` for a file step on the drive, its error's kind only (no path).
fn io_error(what: &str, e: &std::io::Error, trace_id: &str) -> ErrorBody {
    let spec = if matches!(e.raw_os_error(), Some(112 | 39)) {
        &codes::STORE_DISK_FULL
    } else {
        &codes::STORE_IO
    };
    ErrorBody::new(spec, format!("{what}: {}.", e.kind()), trace_id)
}

/// Registers the seven backup tools on `reg` (module docs).
pub fn register_backup_tools(reg: &mut Registry, backups: &Arc<Backups>) {
    // `workspace.doctor`'s backup checks ask these services.
    let _ = reg.backups().set(backups.clone());
    let b = backups.clone();
    reg.register(typed_tool(
        "backup.status",
        "The backup state: its status line, each backup destination (last backup, last run, \
         seen or not) and the run that is out. Paths of unread files only for ui and cli.",
        EffectClass::Read,
        BACKUP_MODULE,
        move |ctx, _args: NoArgs| {
            let b = b.clone();
            Box::pin(async move {
                let workspace = ctx.session.workspace.as_ref().map(|w| w.id.as_str());
                let s = b
                    .status(workspace, is_owner(&ctx.session.caller), &ctx.trace_id)
                    .await?;
                let summary = s.line.clone();
                Ok((s, summary))
            })
        },
    ));

    let b = backups.clone();
    reg.register(typed_tool(
        "backup.destinations",
        "The backup destinations, and the connected drives that could be one (with why not).",
        EffectClass::Read,
        BACKUP_MODULE,
        move |ctx, _args: NoArgs| {
            let b = b.clone();
            Box::pin(async move {
                let workspace = ctx.workspace.as_ref().map(|w| w.ws.clone());
                let r = b.destinations(workspace.as_ref(), &ctx.trace_id).await?;
                let summary = format!(
                    "{} destination(s), {} other drive(s)",
                    r.destinations.len(),
                    r.candidates.len()
                );
                Ok((r, summary))
            })
        },
    ));

    let b = backups.clone();
    reg.register(typed_tool(
        "backup.list",
        "The backups on one destination, newest first, paged. Reads the drive's repository.",
        EffectClass::Read,
        BACKUP_MODULE,
        move |ctx, args: ListArgs| {
            let b = b.clone();
            Box::pin(async move {
                let r = b.list(args, &ctx.trace_id).await?;
                let summary = format!("{} backup(s) listed", r.backups.len());
                Ok((r, summary))
            })
        },
    ));

    let b = backups.clone();
    reg.register(typed_tool(
        "backup.run",
        "Backs up the session's workspace to one destination, or to each in turn: a job. For \
         ui and cli callers only.",
        EffectClass::Write,
        BACKUP_MODULE,
        move |ctx, args: RunArgs| {
            let b = b.clone();
            Box::pin(async move { b.run_tool(ctx, args).await })
        },
    ));

    let b = backups.clone();
    let facts_b = backups.clone();
    let finish_b = backups.clone();
    let replay_b = backups.clone();
    reg.register_with(
        typed_tool(
            "backup.destination_add",
            "Adds a connected drive as a backup destination: makes the backup password on first \
             use, the repository and its marker. Asks every caller; the app only.",
            EffectClass::Write,
            BACKUP_MODULE,
            move |ctx, args: AddArgs| {
                let b = b.clone();
                Box::pin(async move { b.add(ctx, args).await })
            },
        ),
        ToolMeta {
            confirm_policy: ConfirmPolicy::EveryCaller,
            touches: Vec::new(),
            facts: Some(facts_fn(move |input| {
                let b = facts_b.clone();
                Box::pin(async move {
                    let workspace = input.session.workspace.clone();
                    let call = input.idem.map(|i| (i.scope.to_string(), i.key.to_string()));
                    b.add_facts(
                        &input.session.caller,
                        workspace.as_ref(),
                        input.args,
                        call.as_ref(),
                        "",
                    )
                    .await
                })
            })),
            stored: Some(without_sheet),
            finished: Some(Arc::new(move |call| {
                let b = finish_b.clone();
                Box::pin(async move { b.finish_add(call).await })
            })),
            replay: Some(Arc::new(move |scope, key, stored, trace_id| {
                replay_b.refuse_replay(scope, key, stored, trace_id)
            })),
        },
    );

    let b = backups.clone();
    let facts_b = backups.clone();
    reg.register_with(
        typed_tool(
            "backup.destination_remove",
            "Forgets a backup destination and its password entry; its backups stay on the \
             drive. Asks every caller; ui and cli only.",
            EffectClass::Write,
            BACKUP_MODULE,
            move |ctx, args: RemoveArgs| {
                let b = b.clone();
                Box::pin(async move { b.remove(ctx, args).await })
            },
        ),
        ToolMeta {
            confirm_policy: ConfirmPolicy::EveryCaller,
            touches: Vec::new(),
            facts: Some(facts_fn(move |input| {
                let b = facts_b.clone();
                Box::pin(async move {
                    let args: RemoveArgs = serde_json::from_value(input.args.clone())
                        .map_err(|e| invalid(format!("invalid arguments: {e}"), ""))?;
                    let record = b.plan_remove(&input.session.caller, &args.id, "")?;
                    Ok(Some(ConfirmFacts::BackupRemove(BackupRemoveFacts {
                        id: record.id,
                        label: record.label,
                    })))
                })
            })),
            stored: None,
            finished: None,
            replay: None,
        },
    );

    let b = backups.clone();
    reg.register(typed_tool(
        "backup.restore",
        "Restores the whole workspace, a project, an asset or a file from a backup into an \
         empty folder outside the workspace: a job. Nothing in the workspace changes. For ui \
         and cli callers only; the paths in its result go to them only.",
        EffectClass::Write,
        BACKUP_MODULE,
        move |ctx, args: RestoreArgs| {
            let b = b.clone();
            Box::pin(async move { b.restore_tool(ctx, args).await })
        },
    ));
}
