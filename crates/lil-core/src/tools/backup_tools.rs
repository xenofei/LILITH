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

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use lil_platform::volume::Volume;
use lil_platform::{Clock, Env};
use lil_protocol::app::{BackupAddFacts, BackupRemoveFacts, ConfirmFacts, SheetTo};
use lil_protocol::backup::{
    AddState, AddStateReason, BackupAddStateResult, BackupReconnectResult,
    BackupReconnectableResult, ReconnectableDrive,
};
use lil_protocol::codes::{self, CodeSpec};
use lil_protocol::{CallerKind, EffectClass, ErrorBody, Listed, Outcome, ToolOutput};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::dispatcher::KeyRelease;
use super::paging::{offset_of, offset_page};
use super::registry::{
    CallCtx, CallEnd, ConfirmPolicy, FinishedCall, Registry, ToolMeta, facts_fn, typed_tool,
};
use crate::backup::drive::{self, BACKUPS_FOLDER, Found, MARKER_FILE, Marker, Protected, WhyNot};
use crate::backup::pin;
use crate::backup::records::{self, DEFAULT_LABEL, KIND_DRIVE, Record, RunOutcome};
use crate::backup::restic::{self, End, Message, RepoAddr, Restic};
use crate::backup::run::{self, Cancelled, Phase, RunCtx, RunResult, Setup, TAG_MANUAL};
use crate::backup::secret::{self, Secret, entry};
use crate::backup::stage::StageMap;
use crate::backup::status::{self, Known, Running, Status};
use crate::backup::{BackupGuard, Shared, adding, restore, stage};
use crate::events::{CORE_PROCESS, EventBus, FailureLatch, Op, PlaceComponent, PlacedSink};
use crate::jobs::{
    JobCompletion, JobCtx, JobDone, JobFailure, JobFuture, JobHandler, JobSpec, JobSummary, Lane,
    Priority, cancelled_error,
};
use crate::state::{StateDb, StateError, StateRegistry, WorkspaceRef};
use crate::store::{Access, FailPoints, fsops};
use crate::workspace::WorkspaceHub;

/// The module every backup tool declares.
pub const BACKUP_MODULE: &str = "backup";

/// The kind of `backup.run`'s job.
pub const RUN_KIND: &str = "backup.run";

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

/// An add that made the password, from its body until it stands or is undone: in its call's
/// hold ([`CallHold`](crate::tools::CallHold)), then [`Backups::finish_add`]'s. Dropped armed
/// (the call ended before its hook, or the hook itself stopped: a panic, a dropped future), it
/// releases the add's key (or, for a call that ended before its hook, finds the dispatcher's
/// release; or keeps what [`UnsavedAdd::release_key`] found) and undoes the add, which takes
/// `changing` again for its undo ([`Backups::undo_add`]) and lets it go only once that is done. Dropped once the app that asked acknowledged its sheet
/// ([`UnsavedAdd::stand`], or [`SheetAck::shown`]), it lists the drive instead: the sheet was
/// seen.
/// Disarmed ([`UnsavedAdd::disarm`]) once the add is listed or its undo has run.
struct UnsavedAdd {
    backups: Arc<Backups>,
    undo: Option<AddUndo>,
    /// The app that asked acknowledged the sheet: the add stands, whatever stops it now.
    stands: bool,
    /// What [`UnsavedAdd::release_key`] found, once it ran.
    released: Option<bool>,
    /// The call's row, once the hook has it ([`FinishedCall::release`]).
    release: Option<KeyRelease>,
}

/// What undoes an add that made the password, and the lock its undo holds.
///
/// The add lets `changing` go once its folder, record and mark exist, before it waits for its
/// answer's delivery and its sheet's acknowledgement ([`Backups::add`]); its undo takes it
/// again ([`Backups::undo_add`]) and keeps it here. `open` must stay declared before
/// `changing`: fields drop in order, so the add's entry leaves [`Backups::open_adds`] before
/// the lock goes. Else an add waiting for the lock could run its last checks while the entry
/// still says this drive is being undone, and be refused with [`ADD_UNDOING`] for an undo
/// that is done.
struct AddUndo {
    id: String,
    label: String,
    /// Its drive's volume GUID: its folders are found again by it ([`Backups::undo`]), never
    /// by the mount path the add saw.
    volume_guid: String,
    repo_id: String,
    /// `LILITH-Backups` was there before the add.
    existed: bool,
    /// Its entry in [`Backups::open_adds`], till the add stands or its undo is done.
    open: OpenAddGuard,
    /// `changing`, from when its undo takes it again till the undo is done; none before.
    changing: Mutex<Option<tokio::sync::OwnedMutexGuard<()>>>,
}

/// An add that made the password whose answer isn't settled yet, in [`Backups::open_adds`]:
/// its destination id and label, its call and the session that made it, its drive, whether its
/// call ended before its hook, whether its undo has begun, and whether its sheet was
/// acknowledged.
struct OpenAdd {
    id: String,
    label: String,
    call: CallKey,
    session: String,
    volume_guid: String,
    ended: CallEnd,
    undoing: Arc<AtomicBool>,
    ack: Arc<SheetAck>,
}

/// An add that made the password whose entry left [`Backups::open_adds`]: the session that made
/// it, its label, and whether it stood (its sheet acknowledged) or was undone. A late
/// `backup/sheet_shown` is answered from it ([`Backups::sheet_shown`]).
struct SettledSheet {
    session: String,
    label: String,
    stood: bool,
}

/// Whether the app that asked for an add that made the password said its recovery sheet is on
/// screen (`backup/sheet_shown`). One lock decides, so the acknowledgement and the end of the
/// add's wait for it never both win: once shown the add stands, once missed it is undone and a
/// late acknowledgement is refused.
#[derive(Default)]
struct SheetAck {
    state: Mutex<Ack>,
    heard: tokio::sync::Notify,
    /// Held while an acknowledgement is weighed and its add's mark cleared, so a second one
    /// waits for the first's outcome.
    weighing: tokio::sync::Mutex<()>,
}

/// Where an add's acknowledgement is. The committed clear of the add's mark is the decision
/// (Appendix L "The recovery sheet"): for an add that made the password, its mark absent means
/// the add stands and nothing undoes it; its mark present means it is undecided, and only then
/// may it be undone. An undo never writes a mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Ack {
    /// Not acknowledged: its mark is on disk, as the add wrote it.
    #[default]
    Waiting,
    /// Acknowledged in time; the add's mark is being cleared ([`Backups::sheet_shown`]).
    Clearing,
    /// Its mark is cleared: the add stands.
    Shown,
    /// Its mark is on disk and it is undone.
    Missed,
    /// An acknowledgement's clear ended with no known outcome (its call ended meanwhile, or the
    /// mark couldn't be read back): the mark on disk decides ([`Backups::decide_open`]).
    Unknown,
}

/// An acknowledgement clearing its add's mark ([`Ack::Clearing`]): dropped with no decision
/// made (its call ended meanwhile, its clear sent or not), it leaves the add [`Ack::Unknown`],
/// never `Clearing` (the add's task would wait on it for good) nor `Missed` (the clear may have
/// committed).
struct Clearing {
    ack: Arc<SheetAck>,
}

impl Drop for Clearing {
    fn drop(&mut self) {
        let mut state = self.ack.state();
        if *state == Ack::Clearing {
            *state = Ack::Unknown;
            self.ack.heard.notify_one();
        }
    }
}

/// How [`Backups::sheet_shown`] ends when it doesn't refuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SheetAnswer {
    /// Answered `ok`: the add stands.
    Answered,
    /// Not answered: whether the add stands isn't known, so the connection is closed instead
    /// (the app then reads `backup/add_state`), as no refusal may say "not added" of an add
    /// that may stand.
    Unanswered,
}

/// What became of an open add, as its own task decides it under its `weighing`
/// ([`Backups::decide_open`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Decided {
    /// Its mark is cleared: it is listed.
    Stands,
    /// Its mark is on disk: it is undone.
    Undo,
    /// Its mark couldn't be read: nothing is removed, and it is left to the retry.
    Unknown,
}

impl SheetAck {
    fn state(&self) -> std::sync::MutexGuard<'_, Ack> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The sheet was acknowledged: the add stands.
    fn shown(&self) -> bool {
        *self.state() == Ack::Shown
    }

    /// Waits for the acknowledgement, `within` at most, and no longer once `closed` is
    /// cancelled (the connection of the app that asked ended). What came of it is then decided
    /// under `weighing` ([`Backups::decide_open`]), which waits for one still clearing.
    async fn wait_within(
        &self,
        closed: Option<tokio_util::sync::CancellationToken>,
        within: std::time::Duration,
    ) {
        let heard = async {
            match closed {
                Some(closed) => tokio::select! {
                    () = self.heard.notified() => {}
                    () = closed.cancelled() => {}
                },
                None => self.heard.notified().await,
            }
        };
        let _ = tokio::time::timeout(within, heard).await;
    }
}

impl OpenAdd {
    /// Its undo has begun: its call ended before its hook ([`CallEnd::unsettled`]), or it was
    /// decided to be undone ([`Backups::decide_open`], or a late acknowledgement).
    fn undoing(&self) -> bool {
        self.undoing.load(Ordering::SeqCst) || self.ended.unsettled()
    }
}

/// Takes an add's entry out of [`Backups::open_adds`] when it is dropped: the add stands, or
/// its undo is done (its key released first, or kept refused, [`Backups::undo_add`]). What
/// became of it stays for a late `backup/sheet_shown` ([`SettledSheet`]).
struct OpenAddGuard {
    backups: Weak<Backups>,
    id: String,
    call: CallKey,
    ended: CallEnd,
    undoing: Arc<AtomicBool>,
    ack: Arc<SheetAck>,
}

impl Drop for OpenAddGuard {
    fn drop(&mut self) {
        let Some(backups) = self.backups.upgrade() else {
            return;
        };
        let mut adds = backups
            .open_adds
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(i) = adds.iter().position(|a| a.id == self.id) else {
            return;
        };
        let add = adds.remove(i);
        drop(adds);
        let stood = add.ack.shown();
        backups
            .settled_sheets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                add.id,
                SettledSheet {
                    session: add.session,
                    label: add.label,
                    stood,
                },
            );
    }
}

impl UnsavedAdd {
    /// The add's undo, while it is armed.
    fn undo(&self) -> Option<&AddUndo> {
        self.undo.as_ref()
    }

    /// Releases the add's key, through the call's row the hook was given. Whether the key is
    /// free; kept, so a drop after it doesn't release (or count as released) again.
    async fn release_key(&mut self) -> bool {
        let released = match self.release.take() {
            Some(release) => release.release().await,
            None => self.released.unwrap_or(true),
        };
        self.released = Some(released);
        released
    }

    /// The app that asked acknowledged the add's sheet: from now on it stands.
    fn stand(&mut self) {
        self.stands = true;
    }

    /// The add stands, or its undo has run: nothing is undone on drop, and its entry and lock
    /// go now.
    fn disarm(mut self) {
        self.undo.take();
    }
}

impl Drop for UnsavedAdd {
    fn drop(&mut self) {
        let Some(undo) = self.undo.take() else {
            return;
        };
        // Acknowledged before this task could say so: it stands all the same.
        self.stands = self.stands || undo.open.ack.shown();
        if self.stands {
            tracing::error!(destination = %undo.id, "a new backup drive's add stopped after its sheet was seen; the drive is listed");
        } else {
            tracing::error!(destination = %undo.id, "a new backup drive's add stopped before it was settled; the add is undone");
        }
        match tokio::runtime::Handle::try_current() {
            Ok(rt) => {
                let (backups, release) = (self.backups.clone(), self.release.take());
                let (stands, released) = (self.stands, self.released);
                // Not armed again: a fault in this task leaves the add to the next start.
                rt.spawn(async move {
                    let decided = if stands {
                        Decided::Stands
                    } else {
                        backups.decide_open(&undo).await
                    };
                    match decided {
                        Decided::Stands => {
                            backups.list_standing(&undo.id).await;
                            drop(undo);
                            return;
                        }
                        Decided::Unknown => {
                            backups.leave_unknown(&undo);
                            drop(undo);
                            return;
                        }
                        Decided::Undo => {}
                    }
                    let released = match (released, release) {
                        (Some(released), _) => released,
                        (None, Some(release)) => release.release().await,
                        (None, None) => !undo.open.ended.row_kept(),
                    };
                    backups.undo_add(&undo, released).await;
                    drop(undo);
                });
            }
            Err(_) => {
                tracing::error!(destination = %undo.id, "no runtime is left to undo the unsettled add; it stays");
            }
        }
    }
}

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

/// Counts an add that made a new password in [`Backups::fresh_adds`] till it is dropped: its
/// entry in [`Backups::open_adds`] then refuses the other adds and reconnects, or it failed.
struct FreshAdd(Arc<AtomicUsize>);

impl FreshAdd {
    fn new(count: &Arc<AtomicUsize>) -> FreshAdd {
        count.fetch_add(1, Ordering::SeqCst);
        FreshAdd(count.clone())
    }
}

impl Drop for FreshAdd {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Where this start's pass is with a new drive a stopped core left marked
/// ([`Backups::undo_unseen`]), then its retries ([`Backups::retry_left`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    /// The pass hasn't reached it yet.
    Checking,
    /// Its drive wasn't connected: decided once it is.
    Away,
    /// Its drive is here, but its backups couldn't be read: decided again every
    /// [`Setup::left_retry`].
    Failed,
    /// The list of destinations (`suite.toml`) couldn't be read, so whether it has a record
    /// isn't known: decided again every [`Setup::left_retry`], in words that name no drive.
    Unreadable,
    /// Its undo couldn't remove its record (at a start's pass or a retry, or in a live undo,
    /// [`Backups::undo_add`]): decided again every [`Setup::left_retry`], in its own words.
    Unremoved,
    /// Its record is gone (removed by its undo, or never saved), but its password entry or its
    /// folders on its connected drive couldn't be removed: finished by the retry every
    /// [`Setup::left_retry`]. With no record it has no label and no row in the Backups panel:
    /// it never refuses a call ([`Backups::still_checking`]), only an add of its own drive
    /// finishes it first ([`Backups::clear_remnants`]).
    Remnants,
    /// As [`Left::Remnants`], its entry removed, but its drive isn't connected: its folders are
    /// removed once it is (looked at every [`Setup::away_poll`]), or at the retry every
    /// [`Setup::left_retry`].
    RemnantsAway,
    /// Its add's idempotency key, which this core releases at once ([`Release`]), couldn't be
    /// released (its database couldn't be written): it stays as it is, unchecked, till the key
    /// is released, tried again every [`Setup::left_retry`].
    Held,
    /// A live add whose mark couldn't be read when it was to be decided
    /// ([`Backups::leave_unknown`]): nothing is removed, and every [`Setup::left_retry`] the
    /// mark decides it, absent meaning it stands, present that it is undone as a start's.
    Unknown,
}

/// A held add key ([`Backups::held_keys`]): `(scope, key, destination id, label)`.
type HeldKey = (String, String, String, Option<String>);

/// What [`Backups::release_key`] did with an add's idempotency key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Release {
    /// Released (or, its workspace no longer registered, left to expire).
    Done,
    /// Its workspace isn't open read-write here: the key stays pending in the add's mark, and
    /// that workspace's next read-write open releases it before it serves anything
    /// ([`WorkspaceHub::open`]). The drive is decided without it.
    Pending,
    /// The release failed: the drive is held ([`Left::Held`]).
    Failed,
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
/// A failure's message inside a `lil doctor` line: its plain line ([`run::plain`]; restic's
/// text is never in a doctor line), with no full stop, as the line goes on after it.
fn doctor_words(message: &str) -> String {
    run::plain(message).trim_end_matches('.').to_string()
}

/// One backup check's result: its id, its state (`workspace.doctor`'s) and its detail.
pub(crate) type DoctorLine = (String, &'static str, String);

/// The ids of the drives' checks: this, then the destination's id.
pub(crate) const DRIVE_CHECK: &str = "backup.drive.";

/// `backup.destinations` with no destination.
const NO_DRIVE_YET: &str = "backups: no backup drive yet; add one in the Backups panel";

/// `backup.destinations` when the list of them can't be read.
fn destinations_unread(why: &records::Unreadable) -> DoctorLine {
    let detail = format!("backups: {}", why.words());
    ("backup.destinations".to_string(), "problem", detail)
}

/// `lil doctor`'s line for a drive whose password here doesn't open its backups.
const DOCTOR_WRONG_PASSWORD: &str =
    "the password on this PC doesn't open its backups; run lil backup reconnect";
/// `lil doctor`'s words, after a drive's label and after "last backup:", when the record of a
/// destination's backups can't be read from the state database (Appendix L).
const DOCTOR_HISTORY_UNREAD: &str = "LILITH's record of its backups can't be read";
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

/// What a repository's `snapshots` folder holds ([`snapshot_files`]).
enum SnapshotFiles {
    /// There is no repository folder.
    NoRepository,
    /// No file (or no `snapshots` folder).
    None,
    /// A file at least: a backup.
    Some,
    /// The folder couldn't be read.
    Unreadable,
}

/// What the `snapshots` folder of the repository folder `repo` holds: each file there is one
/// backup, and none needs the password to be seen.
fn snapshot_files(repo: &Path) -> SnapshotFiles {
    use std::io::ErrorKind::NotFound;
    match std::fs::metadata(lil_platform::fs::long_path(repo)) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return SnapshotFiles::NoRepository,
        Err(e) if e.kind() == NotFound => return SnapshotFiles::NoRepository,
        Err(_) => return SnapshotFiles::Unreadable,
    }
    let mut entries = match std::fs::read_dir(lil_platform::fs::long_path(&repo.join("snapshots")))
    {
        Ok(entries) => entries,
        Err(e) if e.kind() == NotFound => return SnapshotFiles::None,
        Err(_) => return SnapshotFiles::Unreadable,
    };
    match entries.next() {
        None => SnapshotFiles::None,
        Some(Ok(_)) => SnapshotFiles::Some,
        Some(Err(_)) => SnapshotFiles::Unreadable,
    }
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
    /// One destination; every destination, in `suite.toml`'s order, when absent.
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

/// The job's arguments: no path, no secret.
#[derive(Debug, Serialize, Deserialize)]
struct JobArgs {
    destinations: Vec<String>,
    tag: String,
    /// The run slot's token (module docs).
    token: u64,
}

/// What `backup.destination_add` checked before anything is written.
struct AddPlan {
    volume: Volume,
    label: String,
    /// The destination whose password the new one gets; `None`: the call makes the password.
    first: Option<Record>,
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
                json!({"destinations": left_out}),
            );
        }
        Ok(records)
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
    /// recorded as seen.
    async fn known(
        &self,
        workspace: Option<&str>,
        trace_id: &str,
    ) -> Result<Vec<Known>, ErrorBody> {
        let records = self.shown(trace_id)?;
        let volumes = self.volumes().await;
        let db = self.states.suite();
        let now = self.now();
        let mut known = Vec::with_capacity(records.len());
        for (record, checking) in records {
            let seen = matches!(drive::find(&record.drive(), &volumes), Found::Here(_));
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
                checking,
                workspace_ok,
            });
        }
        Ok(known)
    }

    /// The status of `workspace`'s backups (with none, of any workspace's: module docs of
    /// [`status`]), with paths for a caller that may see them.
    pub(crate) async fn status(
        &self,
        workspace: Option<&str>,
        paths: bool,
        trace_id: &str,
    ) -> Result<Status, ErrorBody> {
        let known = self.known(workspace, trace_id).await?;
        let running = self.slot().as_ref().map(|s| s.running.clone());
        Ok(status::status(&known, running.as_ref(), self.now(), paths))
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
            tokio::spawn(async move {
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
            Ok(known) => {
                let s = status::status(&known, running, self.now(), false);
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
            run::RECONNECT_BUSY_MESSAGE
        } else if self.shared.lock.restoring() {
            run::RESTORE_BUSY_MESSAGE
        } else {
            run::RUN_BUSY_FOR_RESTORE_MESSAGE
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
        let Found::Here(repo) = drive::find(&record.drive(), &volumes) else {
            return Err(ErrorBody::new(
                &codes::BACKUP_DESTINATION_MISSING,
                run::missing_message(&record.label),
                trace_id,
            ));
        };
        if !matches!(self.shared.secrets.get(&entry(&record.id)), Ok(Some(_))) {
            return Err(ErrorBody::new(
                &codes::BACKUP_WRONG_PASSWORD,
                run::wrong_password_message(&record.label),
                trace_id,
            ));
        }
        let operation = self.shared.operations.open(&record.id, None);
        let restic = self.restic(RepoAddr::Folder(repo), &record.id, &operation);
        let (outcome, found) = blocking(move || {
            let mut found = Vec::new();
            let outcome = restic.run_unlocking(&["snapshots"], |m| {
                if let Message::Snapshots(s) = m {
                    found = s;
                }
            });
            (outcome, found)
        })
        .await;
        drop(operation);
        if let Some(e) = restic_error(outcome, &record.label, trace_id) {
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

    /// [`Backups::restic`] for a `snapshots` probe: each of its restic calls runs within
    /// [`restic::PROBE_LIMIT`], so one that unlocks a stale lock (`snapshots`, `unlock`,
    /// `snapshots` once more) may take up to three times that (Appendix L).
    fn probe(&self, repo: RepoAddr, id: &str, operation: &secret::Operation) -> Restic {
        self.restic(repo, id, operation)
            .within(restic::PROBE_LIMIT.min(self.setup.restic_within))
    }

    // -----------------------------------------------------------------------------------------
    // backup.run
    // -----------------------------------------------------------------------------------------

    /// Takes the lock for a run to `destinations` and holds it in the slot: the token the job
    /// carries. `backup.busy` when a run is out.
    fn reserve(&self, first: &str, trace_id: &str) -> Result<u64, ErrorBody> {
        let mut slot = self.slot();
        if slot.is_some() {
            return Err(self.busy(trace_id));
        }
        let guard = self
            .shared
            .lock
            .try_take()
            .ok_or_else(|| self.busy(trace_id))?;
        let token = new_token();
        *slot = Some(RunSlot {
            token,
            guard: Some(guard),
            running: Running {
                destination: first.to_string(),
                phase: Phase::Staging,
                percent: None,
            },
            first: first.to_string(),
            job: None,
        });
        Ok(token)
    }

    /// Lets the slot of `token` go (and the lock with it, unless its job holds it); whether it
    /// was that slot.
    fn release(&self, token: u64) -> bool {
        let mut slot = self.slot();
        if slot.as_ref().is_some_and(|s| s.token == token) {
            *slot = None;
            true
        } else {
            false
        }
    }

    /// The lock for the job of `token`: from its slot, or, for a job no call reserved for
    /// (none is out), taken now. `None`: another run is out.
    fn claim(&self, token: u64, first: &str) -> Option<BackupGuard> {
        let mut slot = self.slot();
        match slot.as_mut() {
            Some(s) if s.token == token => s.guard.take(),
            Some(_) => None,
            None => {
                let guard = self.shared.lock.try_take()?;
                *slot = Some(RunSlot {
                    token,
                    guard: None,
                    running: Running {
                        destination: first.to_string(),
                        phase: Phase::Staging,
                        percent: None,
                    },
                    first: first.to_string(),
                    job: None,
                });
                Some(guard)
            }
        }
    }

    /// The slot of `token` is at `phase` of `destination` now; whether that is a new phase or
    /// destination.
    fn moved_in(
        slot: &mut Option<RunSlot>,
        token: u64,
        destination: &str,
        phase: Phase,
        percent: Option<u8>,
    ) -> bool {
        let Some(s) = slot.as_mut().filter(|s| s.token == token) else {
            return false;
        };
        let moved = s.running.phase != phase || s.running.destination != destination;
        s.running = Running {
            destination: destination.to_string(),
            phase,
            percent,
        };
        moved
    }

    async fn run_tool(
        &self,
        ctx: &CallCtx,
        args: RunArgs,
    ) -> Result<(RunSubmitted, String), ErrorBody> {
        let trace = ctx.trace_id.as_str();
        owner_only(&ctx.session.caller, trace)?;
        let tag = args.tag.unwrap_or_else(|| TAG_MANUAL.to_string());
        if tag != TAG_MANUAL {
            return Err(invalid(
                "Only a manual backup can be started this way.",
                trace,
            ));
        }
        let records = self.records(trace)?;
        // A destination LILITH is still checking, named, or the only kind there is.
        let checking = match &args.destination {
            Some(named) => self.still_checking(Some(named), false, trace),
            None if records.is_empty() => self.still_checking(None, false, trace),
            None => None,
        };
        if let Some(refused) = checking {
            return Err(refused);
        }
        if records.is_empty() {
            return Err(ErrorBody::new(
                &codes::BACKUP_NO_DESTINATION,
                NO_DESTINATION,
                trace,
            ));
        }
        let destinations: Vec<String> = match args.destination {
            Some(d) if records.iter().any(|r| r.id == d) => vec![d],
            Some(_) => {
                return Err(invalid(records::NO_SUCH_DRIVE, trace));
            }
            None => records.iter().map(|r| r.id.clone()).collect(),
        };
        ctx.workspace()?;
        let token = self.reserve(&destinations[0], trace)?;
        let about = only(&destinations).map(str::to_string);
        let spec = JobSpec {
            kind: RUN_KIND,
            lane: Lane::Cpu,
            priority: Priority::for_caller(&ctx.session.caller, false),
            module: BACKUP_MODULE.to_string(),
            args: serde_json::to_value(JobArgs {
                destinations,
                tag,
                token,
            })
            .expect("the job's arguments serialise"),
            project: None,
            asset_id: None,
            doc_id: None,
            expected_secs: 0,
            expected_output_bytes: 0,
            vram_need_mib: None,
            engine: None,
            group: None,
            external_side_effects: false,
        };
        match ctx.jobs.submit(&ctx.job_caller(), spec).await {
            Ok(job) => {
                // A test may hold the call here, after its job started.
                self.held_at("backup.run_submitted").await;
                self.announce(token, &job.job_id);
                let summary = format!("backup job {} is {}", job.job_id, job.status.wire());
                Ok((RunSubmitted { job }, summary))
            }
            Err(e) => {
                if self.release(token) {
                    // No job: the run is of none.
                    self.ended(about.as_deref(), None).await;
                }
                Err(e)
            }
        }
    }

    /// The job's one attempt (module docs): each destination in turn under one lock, the
    /// cancel checked before each.
    async fn run_job(&self, job: &JobCtx) -> Result<JobDone, JobFailure> {
        let trace = job.trace_id.as_str();
        let args: JobArgs = serde_json::from_value(job.spec.args.clone()).map_err(|e| {
            JobFailure::Final(ErrorBody::new(
                &codes::CORE_BUG,
                format!("backup.run's job arguments can't be read: {e}"),
                trace,
            ))
        })?;
        let Some(workspace) = job.workspace.as_ref().map(|w| w.ws.clone()) else {
            return Err(JobFailure::Final(ErrorBody::new(
                &codes::WORKSPACE_REQUIRED,
                "A backup is of the session's workspace, and the job has none.",
                trace,
            )));
        };
        let first = args.destinations.first().cloned().unwrap_or_default();
        let Some(guard) = self.claim(args.token, &first) else {
            return Err(JobFailure::Final(self.busy(trace)));
        };
        // A test may hold the job here, between its claim and its first destination.
        self.held_at("backup.run_claimed").await;
        // Every phase the run reports announces it first, so this matters only for a run
        // cancelled before its first destination, which reports none: while its call's
        // announcement comes late (the job ended first), its first change still comes before
        // its end.
        self.announce(args.token, job.id.as_str());
        let ended = self.each_destination(job, &args, &workspace, &guard).await;
        drop(guard);
        self.release(args.token);
        // A test may hold the job here, after the release and before its end change is queued.
        self.held_at("backup.run_ended").await;
        self.ended(only(&args.destinations), Some(job.id.as_str()))
            .await;
        let results = match ended {
            Ok(results) => results,
            Err(Cancelled) => return Err(JobFailure::Final(cancelled_error(trace))),
        };
        if results.iter().all(|r| r.backup_id.is_none())
            && let Some(first) = results.first()
        {
            let code = first.code.as_deref().unwrap_or(codes::BACKUP_TOOL.code);
            return Err(JobFailure::Final(run::with_detail(
                ErrorBody::new(
                    spec_of(code),
                    first.message.clone().unwrap_or_default(),
                    trace,
                ),
                first.detail.clone(),
            )));
        }
        let rows: Vec<RunRow> = results.iter().map(RunRow::from).collect();
        Ok(JobDone {
            structured: json!({ "results": rows }),
            artifacts: Vec::new(),
            record: None,
            windows: Vec::new(),
        })
    }

    async fn each_destination(
        &self,
        job: &JobCtx,
        args: &JobArgs,
        workspace: &WorkspaceRef,
        guard: &BackupGuard,
    ) -> Result<Vec<RunResult>, Cancelled> {
        let cancel = CancellationToken::new();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(Phase, Option<u8>)>();
        let mut watch = job.cancel.clone();
        let mut results = Vec::new();
        for destination in &args.destinations {
            if cancel.is_cancelled() || *watch.borrow() {
                return Err(Cancelled);
            }
            // What the last destination's run said after it ended is about that one.
            while rx.try_recv().is_ok() {}
            self.progress(job, args.token, destination, Phase::Staging, None);
            let heard = tx.clone();
            let ctx = RunCtx {
                env: self.env.clone(),
                shared: self.shared.clone(),
                states: self.states.clone(),
                workspace: workspace.clone(),
                restic_exe: self.setup.restic_exe.clone(),
                restic_pin: self.setup.restic_pin.clone(),
                lil_exe: self.setup.lil_exe.clone(),
                clock: self.clock.clone(),
                facts: self.setup.facts.clone(),
                restic_env: self.setup.restic_env.clone(),
                on_progress: Arc::new(move |phase, percent| {
                    let _ = heard.send((phase, percent));
                }),
                cancel: cancel.clone(),
                drain_within: self.setup.drain_within,
                restic_within: self.setup.restic_within,
                diagnostics: self.diagnostics(),
                while_paused: self.setup.while_paused.clone(),
            };
            let run = run::backup_holding(ctx, guard.clone(), destination, &args.tag);
            tokio::pin!(run);
            let ended = loop {
                tokio::select! {
                    ended = &mut run => break ended,
                    Some((phase, percent)) = rx.recv() => {
                        self.progress(job, args.token, destination, phase, percent);
                    }
                    changed = watch.changed(), if !cancel.is_cancelled() => {
                        if changed.is_err() || *watch.borrow() {
                            cancel.cancel();
                        }
                    }
                }
            };
            results.push(ended?);
        }
        Ok(results)
    }

    /// A phase or percent the run heard: the job's phase and progress, and `backup_changed`
    /// when the phase or destination changed, queued: the run never waits for it (module docs,
    /// "Sending the changes").
    fn progress(
        &self,
        job: &JobCtx,
        token: u64,
        destination: &str,
        phase: Phase,
        percent: Option<u8>,
    ) {
        let moved = {
            let mut slot = self.slot();
            // Announced first, with the run as it was before this report.
            self.announce_in(&mut slot, token, job.id.as_str());
            let moved = Self::moved_in(&mut slot, token, destination, phase, percent);
            if moved {
                let running = slot.as_ref().map(|s| s.running.clone());
                self.queue_change(
                    Some(destination),
                    Some(phase),
                    Some(job.id.as_str()),
                    running,
                    None,
                );
            }
            moved
        };
        if moved {
            job.set_phase(phase.as_str());
        }
        if let Some(p) = percent {
            job.progress(u64::from(p), 100, None);
        }
    }

    // -----------------------------------------------------------------------------------------
    // backup.destination_add
    // -----------------------------------------------------------------------------------------

    /// Every refusal of `backup.destination_add`, before anything is written (Appendix L).
    /// `call` is the call's idempotency scope and key: the bytes a backup would read are
    /// measured once for it, when it asks, and taken (`last`) by its body.
    async fn plan_add(
        &self,
        caller: &CallerKind,
        workspace: Option<&WorkspaceRef>,
        args: &AddArgs,
        call: Option<&CallKey>,
        last: bool,
        trace_id: &str,
    ) -> Result<AddPlan, ErrorBody> {
        panel_only(caller, trace_id)?;
        // A new drive a stopped core left marked that this start hasn't undone or kept (its
        // pass still running, its drive away, or its backups unreadable), or marks this start
        // couldn't read: no other drive is added till then, so no add takes or makes a
        // password beside it. A live add's own mark needs no check here: while it is unsettled
        // every other add is refused ([`Backups::sheet_wait`]), and once it is undone or stands
        // its mark is gone.
        if self.marks_unread.load(Ordering::SeqCst) {
            return Err(ErrorBody::new(
                &codes::BACKUP_DESTINATION_MISSING,
                MARKS_UNREAD,
                trace_id,
            ));
        }
        if let Some(refused) = self.still_checking(None, true, trace_id) {
            return Err(refused);
        }
        if args.kind != KIND_DRIVE {
            return Err(invalid(
                "Only a drive can be added as a backup destination.",
                trace_id,
            ));
        }
        if let Some(label) = &args.label
            && !records::valid_label(label)
        {
            return Err(invalid(
                "A drive's name has 1 to 64 characters, and no control characters.",
                trace_id,
            ));
        }
        // An add that made the password waits for its sheet: nothing else is added till then.
        if let Some(refused) = self.sheet_wait(trace_id) {
            return Err(refused);
        }
        // A drive whose last add is being undone isn't taken: it will be free in a moment.
        if self.undoing_on(&args.volume_guid) {
            return Err(ErrorBody::new(&codes::BACKUP_BUSY, ADD_UNDOING, trace_id));
        }
        // A hidden destination's drive is taken too.
        let records = self.all_records(trace_id)?;
        if records
            .iter()
            .any(|r| r.volume_guid.eq_ignore_ascii_case(&args.volume_guid))
        {
            return Err(invalid(DRIVE_TAKEN, trace_id));
        }
        let volumes = self.volumes().await;
        let Some(volume) = volumes
            .into_iter()
            .find(|v| v.guid.eq_ignore_ascii_case(&args.volume_guid))
        else {
            return Err(invalid(
                "That drive isn't connected. Connect it, then try again.",
                trace_id,
            ));
        };
        // An earlier add undone on this drive whose record is gone is finished before the add is
        // asked for, or the ask refused ([`Backups::clear_remnants`]); the body does it again
        // under the lock it already holds (`last`).
        // The lock is taken only for a mark on this drive: an ask for another drive never
        // waits for it.
        if !last && self.remnants_on(&volume, &records).await {
            let _changing = self.changing.lock().await;
            let saved = self.all_records(trace_id)?;
            self.clear_remnants(&volume, &saved, trace_id).await?;
        }
        let protected = self.protected(workspace, self.needed_for(call, last)).await;
        if !last {
            self.keep_needed(call, protected.needed_bytes);
        }
        let synced_by = self.setup.facts.synced_by.clone();
        let checked = volume.clone();
        let why_not = blocking(move || {
            drive::candidates(&protected, &[], &[checked], |p: &Path| synced_by(p))
                .into_iter()
                .next()
                .and_then(|c| c.why_not)
        })
        .await;
        if let Some(why) = why_not {
            return Err(refusal(&why, trace_id));
        }
        let label = args
            .label
            .clone()
            .or_else(|| Some(volume.label.clone()).filter(|l| records::valid_label(l)))
            .unwrap_or_else(|| DEFAULT_LABEL.to_string());
        Ok(AddPlan {
            volume,
            label,
            first: {
                let hidden = self.hidden();
                records.into_iter().find(|r| !hidden.contains(&r.id))
            },
        })
    }

    async fn add_facts(
        &self,
        caller: &CallerKind,
        workspace: Option<&WorkspaceRef>,
        args: &Value,
        call: Option<&CallKey>,
        trace_id: &str,
    ) -> Result<Option<ConfirmFacts>, ErrorBody> {
        let args: AddArgs = serde_json::from_value(args.clone())
            .map_err(|e| invalid(format!("invalid arguments: {e}"), trace_id))?;
        let plan = self
            .plan_add(caller, workspace, &args, call, false, trace_id)
            .await?;
        Ok(Some(ConfirmFacts::BackupAdd(BackupAddFacts {
            volume_guid: plan.volume.guid.clone(),
            root: plan.volume.root.display().to_string(),
            volume_label: plan.volume.label.clone(),
            label: plan.label,
            free_bytes: plan.volume.free_bytes,
            new_password: plan.first.is_none(),
            // Only the app adds a drive (`panel_only`).
            sheet_to: SheetTo::Panel,
        })))
    }

    async fn add(&self, ctx: &CallCtx, args: AddArgs) -> Result<(AddResult, String), ErrorBody> {
        let trace = ctx.trace_id.as_str();
        // Before anything: the undo of an add that made the password lives with its call, which
        // only a key tells apart (the dispatcher refuses a write without one first).
        let call = add_call(ctx)?;
        let workspace = ctx.workspace.as_ref().map(|w| w.ws.clone());
        // One change of the destinations at a time, and the checks made again under it: an add
        // that waited for another finds that one's destination, and takes its password.
        let changing = self.changing.clone().lock_owned().await;
        let plan = self
            .plan_add(
                &ctx.session.caller,
                workspace.as_ref(),
                &args,
                Some(&call),
                true,
                trace,
            )
            .await?;
        // A new password refuses every other add and reconnect till its add is settled.
        let fresh_add = plan
            .first
            .is_none()
            .then(|| FreshAdd::new(&self.fresh_adds));
        let password = match &plan.first {
            None => secret::new_password(),
            Some(first) => match self.shared.secrets.get(&entry(&first.id)) {
                Ok(Some(password)) => password,
                Ok(None) => {
                    return Err(ErrorBody::new(
                        &codes::BACKUP_WRONG_PASSWORD,
                        run::wrong_password_message(&first.label),
                        trace,
                    ));
                }
                Err(e) => {
                    return Err(ErrorBody::new(
                        &codes::STORE_IO,
                        format!(
                            "The backup password can't be read from Credential Manager: {}",
                            e.0
                        ),
                        trace,
                    ));
                }
            },
        };
        let taken = self.all_records(trace)?;
        self.clear_remnants(&plan.volume, &taken, trace).await?;
        let id = records::new_id(&taken, &self.marked_ids(trace).await?);
        // An existing `LILITH-Backups` folder is left as it is, even when empty.
        let existed = {
            let backups = plan.volume.root.join(BACKUPS_FOLDER);
            blocking(move || lil_platform::fs::long_path(&backups).is_dir()).await
        };
        let record = self
            .make_repository(&plan, &id, &password, existed, trace)
            .await?;
        // A new password: marked before the record is saved, so a core that stops before its
        // sheet is acknowledged by the app that asked undoes the add at its next start
        // ([`Backups::undo_unseen`]).
        let fresh = plan.first.is_none();
        if fresh {
            let unseen = records::Unseen {
                id: id.clone(),
                volume_guid: plan.volume.guid.clone(),
                repo_id: record.repo_id.clone(),
                existed,
                workspace: ctx.session.workspace_id().to_string(),
                scope: call.0.clone(),
                key: call.1.clone(),
                key_released: false,
                removed: false,
            };
            if let Err(e) = records::mark_unseen(self.states.suite(), &unseen, self.now()).await {
                // No mark to leave it to: with its drive away, its folders stay there.
                self.undo(&plan.volume.guid, Some(&record.repo_id), &id, existed)
                    .await;
                return Err(state_error(&e, trace));
            }
            self.hide(&id);
        }
        if let Err(e) = records::add(&self.env, &record, &self.fp).await {
            let folders = self
                .undo(&plan.volume.guid, Some(&record.repo_id), &id, existed)
                .await;
            if fresh {
                self.undone_add(&id, folders).await;
            }
            return Err(e.to_error(trace));
        }
        if let Err(e) = self.shared.secrets.set(&entry(&id), &password) {
            // An add that took the existing password, listed with no password here.
            let mut listed = false;
            if let Err(e) = records::remove(&self.env, &id, &self.fp).await {
                // Nothing else goes while the record stays, so no drive is listed without its
                // repository. A new password's add keeps its mark and stays hidden, left to the
                // retry as an undo whose record stays; one that took the existing password
                // keeps its record and empty repository, for you to remove in the panel.
                tracing::error!(destination = %id, code = %e.code(), "a backup destination whose password couldn't be saved couldn't be forgotten: nothing else is removed");
                let diagnostics = self.diagnostics();
                diagnostics.report(
                    &codes::CORE_UPKEEP_FAILED,
                    Op::new("backup.forget_destination", &id),
                    "A backup drive that couldn't be added stays in the list of backup drives, because it couldn't be taken out of it.",
                    json!({"destination": id}),
                );
                if fresh {
                    let mut left = self
                        .unseen_left
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    if !left.iter().any(|(l, _)| *l == id) {
                        left.push((id.clone(), Left::Unremoved));
                    }
                } else {
                    listed = true;
                }
                // Its record stays, so the panel shows it (as checking, or as listed): it is
                // announced as any change of the destinations is.
                self.changed(Some(&id), None, None).await;
            } else {
                self.diagnostics().settled(
                    &codes::CORE_UPKEEP_FAILED,
                    Op::new("backup.forget_destination", &id),
                );
                let folders = self
                    .undo(&plan.volume.guid, Some(&record.repo_id), &id, existed)
                    .await;
                if fresh {
                    self.undone_add(&id, folders).await;
                }
            }
            let mut message = format!(
                "The backup password can't be saved in Credential Manager: {}",
                e.0
            );
            if listed {
                if !message.ends_with('.') {
                    message.push('.');
                }
                let label = &record.label;
                message.push_str(&format!(
                    " {label} is still listed, but its password isn't on this PC: run lil backup \
                     reconnect, or remove {label} in the Backups panel."
                ));
            }
            return Err(ErrorBody::new(&codes::STORE_IO, message, trace));
        }
        tracing::info!(destination = %id, new_password = plan.first.is_none(), "a backup drive was added");
        let recovery_sheet = plan.first.is_none().then(|| {
            let grouped = password.grouped();
            RecoverySheet {
                text: sheet_text(&self.made_date(), &grouped),
                password: grouped.to_string(),
            }
        });
        drop(password);
        if recovery_sheet.is_some() {
            let undoing = Arc::new(AtomicBool::new(false));
            let ack = Arc::new(SheetAck::default());
            self.open_adds
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(OpenAdd {
                    id: id.clone(),
                    label: record.label.clone(),
                    call: call.clone(),
                    session: ctx.session.id.clone(),
                    volume_guid: plan.volume.guid.clone(),
                    ended: ctx.hold.end_watch(),
                    undoing: undoing.clone(),
                    ack: ack.clone(),
                });
            // Held until the call's answer is settled ([`Backups::finish_add`]), and undone by
            // its drop if the call ends first.
            ctx.hold.put(UnsavedAdd {
                backups: self
                    .me
                    .upgrade()
                    .expect("the backup tools outlive their calls"),
                undo: Some(AddUndo {
                    id: id.clone(),
                    label: record.label.clone(),
                    volume_guid: plan.volume.guid.clone(),
                    repo_id: record.repo_id.clone(),
                    existed,
                    open: OpenAddGuard {
                        backups: self.me.clone(),
                        id: id.clone(),
                        call: call.clone(),
                        ended: ctx.hold.end_watch(),
                        undoing,
                        ack,
                    },
                    changing: Mutex::new(None),
                }),
                release: None,
                stands: false,
                released: None,
            });
            // Its entry refuses the others from here ([`Backups::sheet_wait`]), so the lock
            // goes before the waits for the delivery and the acknowledgement.
            drop(fresh_add);
            drop(changing);
        } else {
            drop(changing);
            self.changed(Some(&id), None, None).await;
        }
        // A new password's destination is announced once it is listed: its sheet acknowledged
        // ([`Backups::finish_add`]), or its undo.
        let summary = format!("Added {} as a backup drive.", record.label);
        Ok((
            AddResult {
                destination: RecordView::from(&record),
                recovery_sheet,
            },
            summary,
        ))
    }

    /// At the end of every `backup.destination_add` call that reached the dispatcher's stages
    /// ([`ToolMeta::finished`]), with what that call's own add left in its hold: none for
    /// another call's ask or refusal, nor for an add that took an existing password. Its answer
    /// with the sheet was stored: the answer stands, and once it reached its caller
    /// ([`FinishedCall::delivery`]) and that caller acknowledged the sheet
    /// ([`Backups::sheet_shown`]) the add stands and its entry goes. An answer that didn't reach
    /// its caller (the connection had closed, or the write failed), or whose sheet wasn't
    /// acknowledged within the wait or before the connection ended, showed the sheet to nobody
    /// known: its key is released and the add undone, in a task of its own whose undo takes
    /// the lock again (an acknowledged sheet clears the add's mark, module docs). The add let
    /// the lock go before these waits; till it is settled, every other add and reconnect is
    /// refused ([`Backups::sheet_wait`]). Else (the row couldn't be finished, or the answer was cut)
    /// nobody would see the sheet either, and every later drive would inherit a password
    /// nobody has: the add is undone as a failed add is (its record, its entry, its folders),
    /// and the caller is told to add the drive again. `None`: the answer stands.
    async fn finish_add(&self, call: FinishedCall) -> Option<Outcome<ToolOutput>> {
        let mut unsaved = call.hold.take::<UnsavedAdd>()?;
        let (id, label) = {
            let undo = unsaved.undo()?;
            (undo.id.clone(), undo.label.clone())
        };
        // Armed from here: a fault in this hook still undoes the add, its key first.
        unsaved.release = Some(call.release);
        let sheet_sent = call.output.as_ref().is_some_and(|o| {
            o.structured
                .get("recovery_sheet")
                .is_some_and(Value::is_object)
        });
        if call.saved && sheet_sent {
            let backups = self
                .me
                .upgrade()
                .expect("the backup tools outlive their calls");
            let delivery = call.delivery;
            let closed = delivery.closed();
            tokio::spawn(async move {
                // A test may hold the add here, its answer stored and not yet known to have
                // reached the app. Till the add stands or is undone, a retry with its key is
                // refused ([`Backups::refuse_replay`]).
                backups.held_at("backup.before_delivery_wait").await;
                // In the pipe, the answer still has to be on screen: the app that asked says so
                // with `backup/sheet_shown` ([`Backups::sheet_shown`]), within the wait, before
                // its connection ends.
                let delivered = delivery.delivered().await;
                let decided = match unsaved.undo() {
                    Some(undo) => {
                        if delivered {
                            undo.open
                                .ack
                                .wait_within(closed, backups.setup.sheet_ack_within)
                                .await;
                        }
                        backups.decide_open(undo).await
                    }
                    None => return,
                };
                if decided == Decided::Stands {
                    // Acknowledged (its mark cleared): whatever stops this task now, the add
                    // stands.
                    unsaved.stand();
                    // A test may hold the add here, its sheet acknowledged and its entry still
                    // there.
                    backups.held_at("backup.before_unseen_clear").await;
                    backups.list_standing(&id).await;
                    unsaved.disarm();
                    return;
                }
                if decided == Decided::Unknown {
                    if let Some(undo) = unsaved.undo() {
                        backups.leave_unknown(undo);
                    }
                    unsaved.disarm();
                    return;
                }
                if delivered {
                    tracing::warn!(destination = %id, "a new backup drive's recovery sheet was never acknowledged by the app that asked: the add is undone");
                } else {
                    tracing::warn!(destination = %id, "a new backup drive's recovery sheet never reached the app that asked: the add is undone");
                }
                if backups.fp.hit("backup.before_unseen_undo").is_err() {
                    // As if the core stopped here: its next start undoes the add.
                    unsaved.disarm();
                    return;
                }
                // The key first, so a retry never replays the answer of an add undone (till
                // then a replay is refused, [`Backups::refuse_replay`]). A retry till the undo
                // is done is refused at its ask, [`ADD_UNDOING`] (the ask doesn't wait for the
                // lock); the refusal writes nothing and frees its key, so the same key can be
                // sent again. A retry past the ask waits for the lock, which the undo takes again
                // and holds till it is done.
                let released = unsaved.release_key().await;
                if released {
                    backups.record_key_released(&id).await;
                }
                if let Some(undo) = unsaved.undo() {
                    backups.undo_add(undo, released).await;
                }
                unsaved.disarm();
            });
            return None;
        }
        tracing::warn!(destination = %id, "a new backup drive's recovery sheet would never be seen: the add is undone");
        // Decided as the task above decides it: by the mark, under `weighing`.
        let decided = match unsaved.undo() {
            Some(undo) => self.decide_open(undo).await,
            None => return None,
        };
        if decided != Decided::Undo {
            if decided == Decided::Stands {
                self.list_standing(&id).await;
            } else if let Some(undo) = unsaved.undo() {
                self.leave_unknown(undo);
            }
            unsaved.disarm();
            return None;
        }
        // The key first, as above: the entry that refuses a replay goes with the undo.
        let released = unsaved.release_key().await;
        let undone = match unsaved.undo() {
            Some(undo) => self.undo_add(undo, released).await,
            None => false,
        };
        unsaved.disarm();
        if !undone {
            return None;
        }
        Some(Outcome::Error {
            error: ErrorBody::new(
                &codes::STATE_UNAVAILABLE,
                format!("Nothing was added. Add {label} as a backup drive again."),
                call.trace_id.as_str(),
            ),
        })
    }

    /// Lists the new drive `id` whose sheet the app that asked acknowledged: listed first, so
    /// that app finds it at once; then its mark goes and the change is sent.
    async fn list_standing(&self, id: &str) {
        self.unhide(id);
        self.forget_unseen(id).await;
        self.changed(Some(id), None, None).await;
    }

    /// `backup/sheet_shown {destination}` from the session `session` (Appendix L "The recovery
    /// sheet"): the app that asked for the add that made the password shows its recovery sheet,
    /// so the add stands. Its mark is cleared and it is listed before the answer, so a core
    /// that stops after it keeps the add; the add's task then drops its entry and announces
    /// it. A clear that reports an error is decided by the mark read back: still there, the add
    /// is undone, as an unacknowledged one is, and the acknowledgement refused
    /// (`state.unavailable`, "Nothing was added. …"); gone, the add stands (`ok`); unreadable,
    /// it gets no answer ([`SheetAnswer::Unanswered`]). Again for an add that stands: `ok`.
    /// Refused: from another session (`caller.not_allowed`, [`SHEET_NOT_YOURS`]); for an id that
    /// is no such add (`params.invalid`, [`SHEET_UNKNOWN`]); late, while the add is undone (`backup.busy`,
    /// [`ADD_UNDOING`]) or once it is (`state.unavailable`).
    /// The fail point `backup.sheet_request_lost`: an error makes the core close the
    /// connection of a `backup/sheet_shown` before it weighs it, as if it never came.
    pub fn sheet_request_lost(&self) -> bool {
        self.fp.hit("backup.sheet_request_lost").is_err()
    }

    /// The fail point `backup.sheet_answer_lost`: an error makes the core close the connection
    /// of a `backup/sheet_shown` it took, instead of answering it.
    pub fn sheet_answer_lost(&self) -> bool {
        self.fp.hit("backup.sheet_answer_lost").is_err()
    }

    pub async fn sheet_shown(
        &self,
        session: &str,
        destination: &str,
        trace_id: &str,
    ) -> Result<SheetAnswer, ErrorBody> {
        enum Heard {
            Clearing(String, Clearing),
            /// Left till its mark can be read ([`Left::Unknown`]): not known to stand or not.
            Unsettled,
            Before,
            Undoing,
            Undone(String),
            NotYours,
            Unknown,
        }
        // A test may hold the acknowledgement here, before it is weighed against the end of the
        // add's wait.
        self.held_at("backup.before_sheet_decision").await;
        let late = self.fp.hit("backup.sheet_late").is_err();
        // One acknowledgement of an add is weighed at a time: a second waits for the first's
        // outcome, its mark cleared or the add undone.
        let ack = self
            .open_adds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|a| a.id == destination)
            .map(|a| a.ack.clone());
        let _weighing = match &ack {
            Some(ack) => Some(ack.weighing.lock().await),
            None => None,
        };
        let heard = {
            let adds = self
                .open_adds
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            match adds.iter().find(|a| a.id == destination) {
                Some(add) if add.session != session => Heard::NotYours,
                Some(add) => {
                    let mut state = add.ack.state();
                    match *state {
                        Ack::Shown => Heard::Before,
                        // Not while another acknowledgement is weighed (`weighing`).
                        Ack::Missed | Ack::Clearing => Heard::Undoing,
                        // Its mark is on disk: refusing changes nothing there.
                        Ack::Waiting if late || add.undoing() => {
                            *state = Ack::Missed;
                            add.undoing.store(true, Ordering::SeqCst);
                            add.ack.heard.notify_one();
                            Heard::Undoing
                        }
                        // In time, or again after a clear with no known outcome: its mark is
                        // cleared, which decides it ([`Ack`]).
                        Ack::Waiting | Ack::Unknown => {
                            *state = Ack::Clearing;
                            let clearing = Clearing {
                                ack: add.ack.clone(),
                            };
                            Heard::Clearing(add.label.clone(), clearing)
                        }
                    }
                }
                None if self
                    .left()
                    .iter()
                    .any(|(id, l)| id == destination && *l == Left::Unknown) =>
                {
                    // Another session's acknowledgement is refused as a settled add's is. The
                    // app that asked doesn't send one again: it reads `backup/add_state`. Were
                    // one to come from its session, it gets no answer, never "not added".
                    match self
                        .settled_sheets
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .get(destination)
                    {
                        Some(s) if s.session != session => Heard::NotYours,
                        _ => Heard::Unsettled,
                    }
                }
                None => match self
                    .settled_sheets
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get(destination)
                {
                    Some(s) if s.session != session => Heard::NotYours,
                    Some(s) if s.stood => Heard::Before,
                    Some(s) => Heard::Undone(s.label.clone()),
                    None => Heard::Unknown,
                },
            }
        };
        match heard {
            Heard::Clearing(label, _clearing) => {
                // The fail point `backup.mark_cleared` runs once the clear committed, before the
                // add is decided: a test's fault there, or, erring, a clear that reports an error
                // though it committed.
                let cleared = match self.clear_mark(destination).await {
                    Ok(()) => self.fp.hit("backup.mark_cleared").map_err(|_| "io"),
                    Err(kind) => Err(kind),
                };
                // A clear that erred may still have committed (an fsync failure at its commit):
                // the mark, read back under `weighing` through the same actor and after the clear
                // ([`Backups::decide_open`]), says which.
                let on_disk = match cleared {
                    Ok(()) => Some(false),
                    Err(kind) => {
                        tracing::error!(
                            destination,
                            kind,
                            "a new backup drive's mark can't be cleared at its acknowledgement: it is read back"
                        );
                        let diagnostics = self.diagnostics();
                        diagnostics.report(
                            &codes::CORE_UPKEEP_FAILED,
                            Op::new("backup.clear_mark", destination),
                            "The mark that an add of a backup drive isn't settled yet couldn't be cleared.",
                            json!({"destination": destination, "error": kind}),
                        );
                        self.mark_on_disk(destination).await
                    }
                };
                let now = match on_disk {
                    Some(false) => Ack::Shown,
                    Some(true) => Ack::Missed,
                    None => Ack::Unknown,
                };
                {
                    let adds = self
                        .open_adds
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    if let Some(add) = adds.iter().find(|a| a.id == destination) {
                        *add.ack.state() = now;
                        match now {
                            // Shown at once, so an add that comes now takes its password.
                            Ack::Shown => self.unhide(destination),
                            Ack::Missed => add.undoing.store(true, Ordering::SeqCst),
                            _ => {}
                        }
                        add.ack.heard.notify_one();
                    }
                }
                match now {
                    Ack::Shown => {
                        tracing::info!(
                            destination,
                            "a new backup drive's recovery sheet is on screen: the add stands"
                        );
                        Ok(SheetAnswer::Answered)
                    }
                    Ack::Missed => Err(ErrorBody::new(
                        &codes::STATE_UNAVAILABLE,
                        format!("Nothing was added. Add {label} as a backup drive again."),
                        trace_id,
                    )),
                    // Whether it stands isn't known: no answer the app could read as "not added".
                    _ => {
                        tracing::warn!(
                            destination,
                            "a new backup drive's acknowledgement has no known outcome: the connection is closed instead of answering"
                        );
                        Ok(SheetAnswer::Unanswered)
                    }
                }
            }
            // Again: its mark is cleared before this `ok` too, even while the first
            // acknowledgement's clear is still under way.
            Heard::Before => {
                self.forget_unseen(destination).await;
                Ok(SheetAnswer::Answered)
            }
            Heard::Unsettled => {
                tracing::warn!(
                    destination,
                    "a new backup drive's acknowledgement while its mark can't be read: the connection is closed instead of answering"
                );
                Ok(SheetAnswer::Unanswered)
            }
            Heard::Undoing => {
                tracing::warn!(
                    answered = true,
                    destination,
                    "a new backup drive's sheet was acknowledged too late: refused, the add is undone"
                );
                Err(ErrorBody::new(&codes::BACKUP_BUSY, ADD_UNDOING, trace_id))
            }
            Heard::Undone(label) => {
                tracing::warn!(
                    answered = true,
                    destination,
                    "a new backup drive's sheet was acknowledged after its add was undone: refused"
                );
                Err(ErrorBody::new(
                    &codes::STATE_UNAVAILABLE,
                    format!("Nothing was added. Add {label} as a backup drive again."),
                    trace_id,
                ))
            }
            Heard::NotYours => {
                tracing::warn!(
                    answered = true,
                    destination,
                    "backup/sheet_shown refused: another session's add"
                );
                Err(ErrorBody::new(
                    &codes::CALLER_NOT_ALLOWED,
                    SHEET_NOT_YOURS,
                    trace_id,
                ))
            }
            Heard::Unknown => Err(ErrorBody::new(
                &codes::PARAMS_INVALID,
                SHEET_UNKNOWN,
                trace_id,
            )),
        }
    }

    /// `backup/add_state` (Appendix L "The recovery sheet"): where the add that made the
    /// destination `destination` is, for any session, so the app or `lil` that got its answer
    /// knows whether it stood when its acknowledgement got no answer. Read only: it never
    /// acknowledges, settles or changes anything.
    ///
    /// An add still open is `waiting` till its undo begins (`undoing`), and also once its sheet
    /// is acknowledged, till its mark is cleared and its entry gone; one this core settled is
    /// `stood` or `undone`. Else the records answer (another core's add, or one this core
    /// never made): no record is `undone`; while this start couldn't read the marks, any
    /// record is `undoing`, and so is one a stopped core left marked, which this start's pass
    /// hasn't kept or undone yet, or one hidden for an undo that couldn't finish; any other
    /// record is `stood`. Which drives are hidden is read before the records, so a record the
    /// pass keeps or undoes in between is never read as `stood` while it was hidden. A left
    /// drive the pass found away carries `drive_away`, and one whose backups, or the list of
    /// destinations, it couldn't read, `unreadable`. A live undo the retry keeps reads `stood`
    /// ([`Backups::decided`]). An id that isn't a destination id is `params.invalid`.
    pub async fn add_state(
        &self,
        destination: &str,
        trace_id: &str,
    ) -> Result<BackupAddStateResult, ErrorBody> {
        let read = |state| BackupAddStateResult {
            state,
            reason: None,
        };
        if !crate::backup::secret::is_destination_id(destination) {
            return Err(ErrorBody::new(
                &codes::PARAMS_INVALID,
                SHEET_UNKNOWN,
                trace_id,
            ));
        }
        {
            let adds = self
                .open_adds
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(add) = adds.iter().find(|a| a.id == destination) {
                let state = *add.ack.state();
                // Shown, it still reads `waiting`: it stands once its mark is cleared and its
                // entry gone, and the settled sheet says so.
                return Ok(read(match state {
                    Ack::Missed | Ack::Unknown => AddState::Undoing,
                    Ack::Waiting | Ack::Clearing if add.undoing() => AddState::Undoing,
                    Ack::Waiting | Ack::Clearing | Ack::Shown => AddState::Waiting,
                }));
            }
        }
        // A live undo whose record stays is left as a start's is: it reads as that one does
        // (below), not as its settled sheet, till the retry finishes it.
        let left_now = self.left().iter().any(|(id, _)| id == destination);
        if !left_now
            && let Some(settled) = self
                .settled_sheets
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(destination)
        {
            return Ok(read(if settled.stood {
                AddState::Stood
            } else {
                AddState::Undone
            }));
        }
        let hidden = self.hidden().iter().any(|h| h == destination);
        let left = self.left();
        let unread = self.marks_unread.load(Ordering::SeqCst);
        // A test may run code here, between the two reads; an error changes nothing.
        let _ = self.fp.hit("backup.before_add_state_records");
        let records = self.all_records(trace_id)?;
        if !records.iter().any(|r| r.id == destination) {
            return Ok(read(AddState::Undone));
        }
        if !hidden && !unread {
            return Ok(read(AddState::Stood));
        }
        let reason = match left.iter().find(|(id, _)| id == destination) {
            // Away when it was last decided: still away only while its drive (its volume and
            // marker, never a letter) isn't connected now. Here, it is decided at the next
            // retry ([`Backups::retry_left`]), and has no reason till then.
            Some((_, Left::Away)) => {
                let drive = records
                    .iter()
                    .find(|r| r.id == destination)
                    .map(Record::drive);
                let volumes = self.volumes().await;
                let here = blocking(move || drive_here(drive.as_ref(), &volumes)).await;
                (!here).then_some(AddStateReason::DriveAway)
            }
            Some((_, Left::Failed | Left::Unreadable)) => Some(AddStateReason::Unreadable),
            // Decided (undone), only its record's removal failed: no reason a waiting sheet
            // could act on. (One with no record is `undone`, above.)
            Some((
                _,
                Left::Checking
                | Left::Held
                | Left::Unremoved
                | Left::Remnants
                | Left::RemnantsAway
                | Left::Unknown,
            ))
            | None => None,
        };
        Ok(BackupAddStateResult {
            state: AddState::Undoing,
            reason,
        })
    }

    /// An undone add whose key couldn't be released: a retry with the key is refused till a
    /// later start, or its workspace's next open, releases it ([`Backups::refuse_replay`]),
    /// never answered with its stored `ok`.
    fn keep_key_refused(&self, undo: &AddUndo) {
        tracing::warn!(destination = %undo.id, "an undone add's key couldn't be released; a retry with it is refused till a later start releases it");
        let diagnostics = self.diagnostics();
        diagnostics.report(
            &codes::CORE_UPKEEP_FAILED,
            Op::new("backup.release_key", &undo.id),
            "An undone add of a backup drive couldn't be cleared up yet, so asking for the same add again is refused meanwhile.",
            json!({"destination": undo.id}),
        );
        let (scope, key) = undo.open.call.clone();
        self.held_keys
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((scope, key, undo.id.clone(), Some(undo.label.clone())));
    }

    /// Decides an open add that made the password, for its own task (the delivery's and the
    /// acknowledgement's wait over, or a fault): under its `weighing`, so an acknowledgement
    /// weighed meanwhile has finished, and the state is read and set only here or there. The
    /// committed clear of its mark is the decision: shown, it stands; never acknowledged
    /// (`Waiting`) or refused with its mark on disk (`Missed`), it is undone, its mark there by
    /// construction; an acknowledgement whose outcome isn't known (`Unknown`) is decided by the
    /// mark on disk, absent meaning it stands. A mark that can't be read leaves it
    /// [`Decided::Unknown`]: nothing is removed ([`Backups::leave_unknown`]).
    async fn decide_open(&self, undo: &AddUndo) -> Decided {
        let ack = &undo.open.ack;
        // The ordering this relies on: an acknowledgement's clear and the read below go through
        // the same suite `StateDb` actor, which runs its jobs one at a time, first in first out,
        // and runs every job it was sent (a clear whose call was dropped after sending it still
        // runs). The read is sent only once `weighing` is taken, which the acknowledgement held
        // till it ended, so it is queued behind any clear that acknowledgement sent: the read
        // sees that clear if it committed.
        let _weighed = ack.weighing.lock().await;
        let state = *ack.state();
        let decided = match state {
            Ack::Shown => Decided::Stands,
            Ack::Waiting | Ack::Missed => Decided::Undo,
            // `Clearing` can't be seen under `weighing`; read as `Unknown` all the same.
            Ack::Unknown | Ack::Clearing => match self.mark_on_disk(&undo.id).await {
                Some(false) => Decided::Stands,
                Some(true) => Decided::Undo,
                None => Decided::Unknown,
            },
        };
        let mut state = ack.state();
        match decided {
            Decided::Stands => *state = Ack::Shown,
            Decided::Undo => {
                *state = Ack::Missed;
                undo.open.undoing.store(true, Ordering::SeqCst);
            }
            Decided::Unknown => *state = Ack::Unknown,
        }
        decided
    }

    /// Whether the new drive `id`'s mark is on disk, `None` when the marks can't be read (the
    /// fail point `backup.mark_read` errs it). Its error's kind is logged, never its text.
    async fn mark_on_disk(&self, id: &str) -> Option<bool> {
        let read = match self.fp.hit("backup.mark_read") {
            Ok(()) => records::unseen(self.states.suite())
                .await
                .map_err(|e| e.kind()),
            Err(_) => Err("io"),
        };
        match read {
            Ok(marks) => {
                self.diagnostics()
                    .passed(&codes::CORE_UPKEEP_FAILED, Op::of("backup.read_marks"));
                Some(marks.iter().any(|m| m.id == id))
            }
            Err(kind) => {
                tracing::error!(
                    destination = id,
                    kind,
                    "a new backup drive's mark can't be read, so whether its add stands isn't known"
                );
                let diagnostics = self.diagnostics();
                diagnostics.report(
                    &codes::CORE_UPKEEP_FAILED,
                    Op::of("backup.read_marks"),
                    "Which backup drives are still being added couldn't be read.",
                    json!({"destination": id, "error": kind}),
                );
                None
            }
        }
    }

    /// An open add whose mark couldn't be read ([`Decided::Unknown`]): nothing is removed and
    /// its key is kept; it stays hidden, left as [`Left::Unknown`], and the left drives' retry
    /// decides it by the same read ([`Backups::decide_left`]), as the next start does by its
    /// mark.
    fn leave_unknown(&self, undo: &AddUndo) {
        tracing::warn!(destination = %undo.id, "a new backup drive is left checking till its mark can be read");
        let mut left = self
            .unseen_left
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !left.iter().any(|(l, _)| *l == undo.id) {
            left.push((undo.id.clone(), Left::Unknown));
        }
    }

    /// Undoes an add that made the password: its record, then its entry and folders (a record
    /// that can't be removed keeps its entry too); whether it was undone. Unlike a start's undo
    /// ([`Backups::undo_unseen`]), it reads no `snapshots` first: from its mark until this undo
    /// the destination is hidden from `backup.run`, `backup.list` and `backup.status`
    /// ([`Backups::records`]), so no run can have used its repository. `released`: its key was
    /// released before. Else its mark stays, recorded as removed, so a later start (a suite
    /// key) or its workspace's next open releases the key and drops the mark without touching
    /// the drive, and till then a retry with the key is refused ([`Backups::refuse_replay`]),
    /// never answered with the add's stored `ok`. An entry that can't be removed leaves the add
    /// as a start's undo with no record is left ([`Left::Remnants`]): its mark stays, and the
    /// left drives' retry removes the entry, with no restart.
    async fn undo_add(&self, undo: &AddUndo, released: bool) -> bool {
        let id = undo.id.as_str();
        // Decided to be undone ([`Backups::decide_open`]): its mark is on disk.
        // The add let the lock go while it waited: its undo takes it again, kept till the undo
        // is done and its entry gone ([`AddUndo`]).
        let changing = self.changing.clone().lock_owned().await;
        *undo.changing.lock().unwrap_or_else(PoisonError::into_inner) = Some(changing);
        if let Err(e) = records::remove(&self.env, id, &self.fp).await {
            tracing::error!(destination = %id, code = %e.code(), "the add whose sheet would never be seen couldn't be undone: its record stays, and the left drives' retry undoes it");
            let diagnostics = self.diagnostics();
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                Op::new("backup.undo_add", id),
                "An add of a backup drive that didn't finish couldn't be undone yet; it is tried again.",
                json!({"destination": id, "code": e.code()}),
            );
            if !released {
                self.keep_key_refused(undo);
            }
            // Still hidden, and marked: left as a start's undo whose removal failed is, so the
            // left drives' retry ([`Backups::retry_left`]) finishes it with no restart, and till
            // then it gets that undo's words.
            let mut left = self
                .unseen_left
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if !left.iter().any(|(l, _)| l == id) {
                left.push((id.to_string(), Left::Unremoved));
            }
            return false;
        }
        let entry_stays = match self.shared.secrets.remove(&entry(id)) {
            Ok(_) => false,
            Err(e) => {
                tracing::error!(destination = %id, error = %e.0, "an undone add's password entry couldn't be removed; the left drives' retry removes it");
                let diagnostics = self.diagnostics();
                diagnostics.report(
                    &codes::CORE_UPKEEP_FAILED,
                    Op::new("backup.undo_add", id),
                    "An add of a backup drive that didn't finish couldn't be undone yet; it is tried again.",
                    json!({"destination": id}),
                );
                true
            }
        };
        let folders = self
            .undo(&undo.volume_guid, Some(&undo.repo_id), id, undo.existed)
            .await;
        // Something stays (its entry, or its folders: its drive away, or a removal that
        // failed): its mark stays, and the left drives' retry finishes it, as a start's undo
        // whose record is gone ([`Backups::undo_left`]).
        let remnant = match folders {
            Folders::Away => Some(Left::RemnantsAway),
            Folders::Stay => Some(Left::Remnants),
            Folders::Gone => entry_stays.then_some(Left::Remnants),
        };
        if let Some(remnant) = remnant {
            if !released {
                self.keep_key_refused(undo);
            }
            self.set_remnant(id, remnant);
        } else if released {
            self.add_undone(id);
            self.forget_unseen(id).await;
        } else {
            self.add_undone(id);
            self.keep_key_refused(undo);
            if let Err(e) = records::flag_removed(self.states.suite(), id).await {
                tracing::error!(destination = %id, kind = e.kind(), "an undone add's mark can't be recorded as removed; the next start checks it again");
                let diagnostics = self.diagnostics();
                diagnostics.report(
                    &codes::CORE_UPKEEP_FAILED,
                    Op::new("backup.flag_mark", id),
                    "That an undone add of a backup drive is over couldn't be written down; the core's next start looks at it again.",
                    json!({"destination": id, "error": e.kind()}),
                );
            } else {
                self.mark_flagged(id);
            }
            self.unhide(id);
        }
        self.changed(Some(id), None, None).await;
        true
    }

    /// The mark of the undone add of `id` was recorded as done with (QA-114).
    fn mark_flagged(&self, id: &str) {
        self.diagnostics()
            .settled(&codes::CORE_UPKEEP_FAILED, Op::new("backup.flag_mark", id));
    }

    /// Nothing is left to undo of the add of `id`: what stopped its undo before is over (QA-114).
    fn add_undone(&self, id: &str) {
        self.diagnostics()
            .settled(&codes::CORE_UPKEEP_FAILED, Op::new("backup.undo_add", id));
    }

    /// Forgets the mark of the new drive `id` ([`records::clear_unseen`]): its sheet was
    /// acknowledged by the app that asked, or its add is undone. A mark that stays is undone at the next start.
    /// It is listed again ([`Backups::records`]).
    async fn forget_unseen(&self, id: &str) {
        if let Err(e) = self.clear_mark(id).await {
            tracing::error!(
                destination = id,
                kind = e,
                "a new backup drive's mark can't be cleared; the next start checks it again"
            );
            let diagnostics = self.diagnostics();
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                Op::new("backup.clear_mark", id),
                "The mark that an add of a backup drive isn't settled yet couldn't be cleared.",
                json!({"destination": id, "error": e}),
            );
        }
        self.unhide(id);
    }

    /// Records that the key of the undone add of `id` was released
    /// ([`records::set_key_released`]); one that can't be recorded is released again later.
    async fn record_key_released(&self, id: &str) {
        let diagnostics = self.diagnostics();
        let op = Op::new("backup.record_key_released", id);
        if let Err(e) = records::set_key_released(self.states.suite(), id).await {
            tracing::warn!(
                destination = id,
                kind = e.kind(),
                "an undone add's released key can't be recorded"
            );
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                op,
                "That an undone add of a backup drive is over couldn't be written down; it is tried again.",
                json!({"destination": id, "error": e.kind()}),
            );
        } else {
            diagnostics.settled(&codes::CORE_UPKEEP_FAILED, op);
        }
    }

    /// Clears the new drive `id`'s mark (the fail point `backup.unseen_clear` errs it); its
    /// error's kind ([`StateError::kind`]; `io` for the fail point), never its text.
    async fn clear_mark(&self, id: &str) -> Result<(), &'static str> {
        match self.fp.hit("backup.unseen_clear") {
            Ok(()) => records::clear_unseen(self.states.suite(), id)
                .await
                .map_err(|e| e.kind())?,
            Err(_) => return Err("io"),
        }
        self.diagnostics()
            .settled(&codes::CORE_UPKEEP_FAILED, Op::new("backup.clear_mark", id));
        Ok(())
    }

    /// At the core's start, before anything is served: hides each new drive whose add made the
    /// password and whose sheet a stopped core never heard acknowledged by the app that asked
    /// ([`records::Unseen`]), so nothing backs up to it, lists or restores from it (it is shown
    /// as `checking`); one removed since is left alone. Then releases each add's idempotency key
    /// in the suite `state.db` ([`Backups::release_key`]), so no retry with it can be answered
    /// with its stored `ok`. A workspace's key stays pending: no workspace is open yet, and the
    /// workspace's first read-write open releases it before it serves anything (the default's
    /// as the core starts). A key that can't be released leaves its drive as it is, unchecked
    /// and shown as `checking`, till a retry ([`Backups::retry_left`]) or a later start
    /// releases it, and a retry with it is refused ([`Backups::refuse_replay`]). Marks that
    /// can't be read refuse every add till the next start. What it returns is for
    /// [`Backups::undo_unseen`], once the core serves. Its log lines name the destination only.
    pub async fn hide_unseen(&self, hub: &WorkspaceHub) -> Vec<records::Unseen> {
        let db = self.states.suite();
        let read = match self.fp.hit("backup.unseen_read") {
            Ok(()) => records::unseen(db).await.ok(),
            Err(_) => None,
        };
        let Some(mut marks) = read else {
            self.marks_unread.store(true, Ordering::SeqCst);
            tracing::error!(
                "the new backup drives whose sheet nobody saw can't be read; no drive is added till the next start reads them"
            );
            let diagnostics = self.diagnostics();
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                Op::of("backup.read_marks"),
                "Which backup drives are still being added couldn't be read. No backup drive can be added until LILITH's core has started again.",
                Value::Null,
            );
            return Vec::new();
        };
        self.diagnostics()
            .passed(&codes::CORE_UPKEEP_FAILED, Op::of("backup.read_marks"));
        // A remove flags the mark before it drops the record: a record still there (or one
        // that can't be read) means the remove didn't happen, and the mark is checked.
        for mark in &mut marks {
            mark.removed &= matches!(records::find(&self.env, &mark.id), Ok(None));
        }
        for mark in marks.iter().filter(|m| !m.removed) {
            tracing::warn!(
                destination = %mark.id,
                "a new backup drive whose recovery sheet nobody saw is checked before it is used"
            );
            self.hide(&mark.id);
            self.unseen_left
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((mark.id.clone(), Left::Checking));
        }
        for mark in marks.iter_mut().filter(|m| !m.key_released) {
            match self.release_key(hub, mark).await {
                Release::Done => {
                    mark.key_released = true;
                    self.record_key_released(&mark.id).await;
                    continue;
                }
                Release::Pending => continue,
                Release::Failed => {}
            }
            let label = records::find(&self.env, &mark.id)
                .ok()
                .flatten()
                .map(|r| r.label);
            self.held_keys
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((mark.scope.clone(), mark.key.clone(), mark.id.clone(), label));
            if !mark.removed {
                self.set_left(&mark.id, Left::Held);
            }
        }
        marks
    }

    /// [`ToolMeta::replay`] of `backup.destination_add`: a retry whose add isn't settled yet
    /// ([`Backups::open_adds`]) is refused with [`ADD_UNDOING`] while it is being undone (its
    /// stored `ok` would name a drive about to go), else with [`ADD_SETTLING`]; one whose key
    /// couldn't be released, at this start ([`Backups::hide_unseen`]), by an undo
    /// ([`Backups::undo_add`]) or by its workspace's open ([`Backups::release_pending`]), is
    /// refused in the words for its drive while it is left, else "Nothing was added."; and
    /// any, in a workspace opened while the marks couldn't be read, with [`KEYS_UNKNOWN`]. Past
    /// those guards, by what it says, not by when it is asked ([`Backups::refuse_gone`]): a
    /// stored `ok` whose destination is hidden now, or has no record now (undone, or removed
    /// since), or whose records can't be read ([`KEYS_UNKNOWN`]).
    fn refuse_replay(
        &self,
        scope: &str,
        key: &str,
        stored: &ToolOutput,
        trace_id: &str,
    ) -> Option<ErrorBody> {
        let open = self
            .open_adds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|a| a.call.0 == scope && a.call.1 == key)
            .map(OpenAdd::undoing);
        if let Some(undoing) = open {
            let words = if undoing { ADD_UNDOING } else { ADD_SETTLING };
            return Some(ErrorBody::new(&codes::BACKUP_BUSY, words, trace_id));
        }
        let held = self
            .held_keys
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|(s, k, _, _)| s == scope && k == key)
            .map(|(_, _, id, label)| (id.clone(), label.clone()));
        let Some((id, label)) = held else {
            // The scope is `<caller kind>|<workspace id or none>` (CORE-016).
            let workspace = scope.rsplit_once('|').map_or("", |(_, ws)| ws);
            let blind = self
                .blind
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .any(|b| b == workspace);
            if blind {
                return Some(ErrorBody::new(
                    &codes::STATE_UNAVAILABLE,
                    KEYS_UNKNOWN,
                    trace_id,
                ));
            }
            return self.refuse_gone(stored, trace_id);
        };
        Some(
            self.still_checking(Some(&id), false, trace_id)
                .unwrap_or_else(|| {
                    ErrorBody::new(
                        &codes::STATE_UNAVAILABLE,
                        label.map_or_else(
                            || NOTHING_ADDED.to_string(),
                            |label| {
                                format!("Nothing was added. Add {label} as a backup drive again.")
                            },
                        ),
                        trace_id,
                    )
                }),
        )
    }

    /// [`Backups::refuse_replay`]'s check by content: the stored `ok` of an add whose
    /// destination is hidden now (a drive a stopped core left, not yet decided) is refused in
    /// the still-checking words for that drive, or, with none to say (no record names it), as
    /// below, with [`KEYS_UNKNOWN`] while its record is there; one whose destination has no
    /// record now is refused, however it went (undone, or removed since): that add didn't
    /// stay.
    fn refuse_gone(&self, stored: &ToolOutput, trace_id: &str) -> Option<ErrorBody> {
        let destination = &stored.structured["destination"];
        let id = destination["id"].as_str()?;
        let label = destination["label"].as_str().unwrap_or(DEFAULT_LABEL);
        let mut hidden = self.hidden().iter().any(|h| h == id);
        if hidden {
            // A test may run code here, between the two reads; an error changes nothing.
            let _ = self.fp.hit("backup.before_gone_check");
            if let Some(refused) = self.still_checking(Some(id), false, trace_id) {
                return Some(refused);
            }
            // Nothing checked by name: read again, as a check decided meanwhile (kept, so
            // unhidden) may have ended; one kept replays its stored `ok`.
            hidden = self.hidden().iter().any(|h| h == id);
        }
        // Hidden with nothing checked by name (its record gone, or a check by a core that
        // stopped, not yet begun): what its record says, and while it is still there, that it
        // can't be told yet.
        match records::find(&self.env, id) {
            Ok(Some(_)) if hidden => Some(ErrorBody::new(
                &codes::STATE_UNAVAILABLE,
                KEYS_UNKNOWN,
                trace_id,
            )),
            Ok(Some(_)) => None,
            Ok(None) => Some(ErrorBody::new(
                &codes::STATE_UNAVAILABLE,
                format!(
                    "That add of {label} didn't stay. Check the Backups panel, and add it again \
                     if it isn't listed."
                ),
                trace_id,
            )),
            Err(_) => Some(ErrorBody::new(
                &codes::STATE_UNAVAILABLE,
                KEYS_UNKNOWN,
                trace_id,
            )),
        }
    }

    /// Once the core serves (restic's password command asks it), with the marks
    /// [`Backups::hide_unseen`] read, under the destinations' lock: one whose drive is done
    /// with (removed, or undone at an earlier start) is cleared without touching its drive once
    /// its add's key is released, and else left for the open that releases the key; one whose
    /// key couldn't be released is left as it is (held); one removed once the core served (no
    /// longer left: the remove dealt with its mark) is skipped; and each other is checked in
    /// turn ([`Backups::undo_left`]), whether its key is released or pending: kept, undone as a
    /// failed add is, or left marked. One kept or undone is announced and unhidden
    /// ([`Backups::decided`]). Those left are decided again with no restart
    /// ([`Backups::retry_left`]), or at the next start.
    pub async fn undo_unseen(&self, marks: Vec<records::Unseen>) {
        if marks.is_empty() {
            return;
        }
        // A test may hold the pass here, before it starts.
        self.held_at("backup.before_unseen_pass").await;
        let _changing = self.changing.lock().await;
        let volumes = self.volumes().await;
        for mark in marks {
            let id = mark.id.as_str();
            if mark.removed {
                if mark.key_released {
                    self.forget_unseen(id).await;
                } else {
                    tracing::info!(
                        destination = id,
                        "a new backup drive done with keeps its mark till its add's key is released"
                    );
                }
                continue;
            }
            match self.left().iter().find(|(l, _)| l == id) {
                // Removed since the start read the marks (a remove takes this lock too, and
                // drops the destination from the left ones): its record, entry and mark were
                // the remove's to handle, and its drive is left as it is.
                None => {
                    tracing::info!(
                        destination = id,
                        "a new backup drive removed once the core served isn't checked"
                    );
                    continue;
                }
                // Its key could still answer a retry with the stored `ok`: the mark stays, and
                // its drive as it is, till the key is released.
                Some((_, Left::Held)) => {
                    tracing::warn!(
                        destination = id,
                        "a new backup drive whose add's key isn't released is left as it is till it is"
                    );
                    continue;
                }
                Some(_) => {}
            }
            match self.undo_left(&mark, &volumes).await {
                Ok(undone) => self.decided(id, undone).await,
                Err(left) => self.set_left(id, left),
            }
        }
    }

    /// After the start's pass ([`Backups::undo_unseen`]), while a new drive it left is still
    /// left, with no restart: one whose drive was away is decided once its volume is connected
    /// (looked at every [`Setup::away_poll`]), and one whose backups couldn't be read, whose
    /// undo failed or whose add's key couldn't be released is decided again every
    /// [`Setup::left_retry`] ([`Backups::decide_left`]). It runs for as long as the core
    /// serves, so a drive left later (a live undo whose record couldn't be removed,
    /// [`Backups::undo_add`]) is retried too, within [`Setup::left_retry`] after it was left;
    /// it ends when `stop` (the core's drain) is cancelled. Whether a retry is due is read on
    /// the core's clock (QA-031), so a test moves it; each look first hits the fail point
    /// `backup.left_look`, so a test counts the looks.
    pub async fn retry_left(&self, hub: &WorkspaceHub, stop: &CancellationToken) {
        let mut since = self.clock.monotonic();
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                () = tokio::time::sleep(self.setup.away_poll) => {}
            }
            // A test counts the looks here; an error changes nothing.
            let _ = self.fp.hit("backup.left_look");
            let now = self.clock.monotonic();
            if self.left().is_empty() {
                since = now;
                continue;
            }
            let due = now.saturating_sub(since) >= self.setup.left_retry;
            if due {
                since = now;
            }
            self.decide_left(hub, due).await;
        }
    }

    /// One round of [`Backups::retry_left`]: the left drives due now (each away one whose volume
    /// is connected; when `due`, each one that failed or is held too) are decided as the start's
    /// pass decides them, one change of the destinations at a time under the same lock, with
    /// their marks read again under it (a remove meanwhile took its drive off the left ones). A
    /// held one is decided once its key is released ([`Backups::release_key`]); one whose key
    /// is pending is decided without it. With no away one, and none due, it reads nothing.
    async fn decide_left(&self, hub: &WorkspaceHub, due: bool) {
        let left = self.left();
        if !left.iter().any(|(_, l)| {
            matches!(l, Left::Away | Left::RemnantsAway) || (due && *l != Left::Checking)
        }) {
            return;
        }
        let volumes = self.volumes().await;
        // Which drives found away are connected now, for their words, read on the blocking
        // pool.
        let away: Vec<(String, Option<drive::DriveRecord>)> = left
            .iter()
            .filter(|(_, l)| *l == Left::Away)
            .map(|(id, _)| {
                let record = records::find(&self.env, id).ok().flatten();
                (id.clone(), record.as_ref().map(Record::drive))
            })
            .collect();
        let here = {
            let volumes = volumes.clone();
            blocking(move || {
                away.into_iter()
                    .filter(|(_, d)| drive_here(d.as_ref(), &volumes))
                    .map(|(id, _)| id)
                    .collect::<Vec<_>>()
            })
            .await
        };
        *self
            .away_here
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = here;
        let Ok(marks) = records::unseen(self.states.suite()).await else {
            tracing::warn!("the new backup drives left checking can't be read; tried again soon");
            let diagnostics = self.diagnostics();
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                Op::of("backup.read_marks"),
                "Which backup drives are still being added couldn't be read.",
                Value::Null,
            );
            return;
        };
        self.diagnostics()
            .passed(&codes::CORE_UPKEEP_FAILED, Op::of("backup.read_marks"));
        // A live add whose mark couldn't be read ([`Left::Unknown`]) and whose mark is absent:
        // the acknowledgement's clear committed, so it stands.
        let stood = |marks: &[records::Unseen]| -> Vec<String> {
            if !due {
                return Vec::new();
            }
            self.left()
                .into_iter()
                .filter(|(id, l)| *l == Left::Unknown && !marks.iter().any(|m| m.id == *id))
                .map(|(id, _)| id)
                .collect()
        };
        let now = |mark: &records::Unseen| match left.iter().find(|(id, _)| *id == mark.id) {
            Some((_, Left::Away)) => volumes
                .iter()
                .any(|v| v.guid.eq_ignore_ascii_case(&mark.volume_guid)),
            Some((_, Left::RemnantsAway)) => {
                due || volumes
                    .iter()
                    .any(|v| v.guid.eq_ignore_ascii_case(&mark.volume_guid))
            }
            Some((
                _,
                Left::Failed
                | Left::Unreadable
                | Left::Unremoved
                | Left::Remnants
                | Left::Held
                | Left::Unknown,
            )) => due,
            Some((_, Left::Checking)) | None => false,
        };
        let wanted: Vec<String> = marks
            .iter()
            .filter(|m| now(m))
            .map(|m| m.id.clone())
            .collect();
        if wanted.is_empty() && stood(&marks).is_empty() {
            return;
        }
        let _changing = self.changing.lock().await;
        // A test may run code here, with the lock held, before anything is decided.
        let _ = self.fp.hit("backup.before_left_retry");
        let Ok(marks) = records::unseen(self.states.suite()).await else {
            tracing::warn!("the new backup drives left checking can't be read; tried again soon");
            let diagnostics = self.diagnostics();
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                Op::of("backup.read_marks"),
                "Which backup drives are still being added couldn't be read.",
                Value::Null,
            );
            return;
        };
        for id in stood(&marks) {
            tracing::info!(destination = %id, "a new backup drive's mark is cleared, so its acknowledgement was heard: the add stands");
            self.decided(&id, false).await;
        }
        let volumes = self.volumes().await;
        for mut mark in marks.into_iter().filter(|m| wanted.contains(&m.id)) {
            let id = mark.id.clone();
            if !self.left().iter().any(|(l, _)| *l == id) {
                continue;
            }
            if !mark.key_released {
                match self.release_key(hub, &mark).await {
                    Release::Failed => continue,
                    Release::Pending => {}
                    Release::Done => {
                        mark.key_released = true;
                        self.record_key_released(&id).await;
                        self.held_keys
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .retain(|(_, _, held, _)| *held != id);
                        // A test may run code here, once the released key is no longer held.
                        let _ = self.fp.hit("backup.key_unheld");
                    }
                }
            }
            if mark.removed {
                if mark.key_released {
                    self.forget_unseen(&id).await;
                }
                continue;
            }
            match self.undo_left(&mark, &volumes).await {
                Ok(undone) => self.decided(&id, undone).await,
                Err(left) => self.set_left(&id, left),
            }
        }
    }

    /// One new drive a stopped core left marked ([`Backups::undo_unseen`]). Kept (`Ok(false)`)
    /// when another destination names its repository, or when, with its record, its repository
    /// holds a backup ([`Backups::holds_a_backup`]). Else undone (`Ok(true)`): its record (its
    /// drive here) if it is still the add's (the same repository), then its password's entry,
    /// then, its drive here, the folders it made, unless they hold a backup. With no record
    /// (removed by its undo, or never saved) nothing waits for its drive but its folders: its
    /// entry is removed at once, connected or not. Left marked (`Err`, with why) when its drive
    /// is away, the destinations or its backups can't be read or a step fails. Its log lines
    /// name the destination only.
    async fn undo_left(&self, mark: &records::Unseen, volumes: &[Volume]) -> Result<bool, Left> {
        let id = mark.id.as_str();
        let Ok(saved) = records::load(&self.env) else {
            tracing::error!(
                destination = id,
                "an add whose sheet nobody saw can't be undone till the destinations can be read"
            );
            let diagnostics = self.diagnostics();
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                Op::new("backup.undo_add", id),
                "An add of a backup drive that didn't finish couldn't be undone yet; it is tried again.",
                json!({"destination": id}),
            );
            return Err(Left::Unreadable);
        };
        if saved
            .iter()
            .any(|r| r.id != mark.id && r.repo_id == mark.repo_id)
        {
            tracing::warn!(
                destination = id,
                "a new backup drive whose sheet wasn't known to be seen shares its repository with another destination: it is kept"
            );
            return Ok(false);
        }
        let here = |volumes: &[Volume]| volume_here(volumes, &mark.volume_guid);
        // A record of another repository took the id since: neither it nor its entry is the
        // add's. No record: the core stopped before it saved one, or it was removed.
        let had_record = saved.iter().any(|r| r.id == mark.id);
        let ours = match saved.iter().find(|r| r.id == mark.id) {
            Some(record) => {
                let Some(volume) = here(volumes) else {
                    tracing::warn!(
                        destination = id,
                        "a new backup drive whose sheet nobody saw isn't here; it is checked once it is connected"
                    );
                    return Err(Left::Away);
                };
                match self.holds_a_backup(mark, &volume.root).await {
                    None => {
                        tracing::warn!(
                            destination = id,
                            "a new backup drive's backups can't be read; it stays as it is, and is checked again soon"
                        );
                        let diagnostics = self.diagnostics();
                        diagnostics.report(
                            &codes::CORE_UPKEEP_FAILED,
                            Op::new("backup.undo_add", id),
                            "An add of a backup drive that didn't finish couldn't be undone yet; it is tried again.",
                            json!({"destination": id}),
                        );
                        return Err(Left::Failed);
                    }
                    Some(true) => {
                        tracing::warn!(
                            destination = id,
                            "a new backup drive whose sheet wasn't known to be seen holds a backup: it is kept"
                        );
                        return Ok(false);
                    }
                    Some(false) => {}
                }
                if record.repo_id != mark.repo_id {
                    false
                } else if records::remove(&self.env, id, &self.fp).await.is_err() {
                    // Its entry stays with it.
                    tracing::error!(
                        destination = id,
                        "an add whose sheet nobody saw keeps its record till it is checked again"
                    );
                    let diagnostics = self.diagnostics();
                    diagnostics.report(
                        &codes::CORE_UPKEEP_FAILED,
                        Op::new("backup.undo_add", id),
                        "An add of a backup drive that didn't finish couldn't be undone yet; it is tried again.",
                        json!({"destination": id}),
                    );
                    return Err(Left::Unremoved);
                } else {
                    true
                }
            }
            None => true,
        };
        if ours && self.shared.secrets.remove(&entry(id)).is_err() {
            tracing::error!(
                destination = id,
                "an undone add's password entry can't be removed; it is tried again soon"
            );
            let diagnostics = self.diagnostics();
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                Op::new("backup.undo_add", id),
                "An add of a backup drive that didn't finish couldn't be undone yet; it is tried again.",
                json!({"destination": id}),
            );
            return Err(Left::Remnants);
        }
        let Some(volume) = here(volumes) else {
            tracing::info!(
                destination = id,
                "an undone add's folders are removed once its drive is connected"
            );
            return Err(Left::RemnantsAway);
        };
        // With no record (and now no entry) a backup in its repository is left as it is: the
        // folder answers ([`Backups::holds_a_backup`]). With one, that was checked above.
        let holds = if had_record {
            Some(false)
        } else {
            self.holds_a_backup(mark, &volume.root).await
        };
        match holds {
            None => {
                tracing::warn!(
                    destination = id,
                    "an undone add's folders can't be read; they are tried again soon"
                );
                let diagnostics = self.diagnostics();
                diagnostics.report(
                    &codes::CORE_UPKEEP_FAILED,
                    Op::new("backup.undo_add", id),
                    "An add of a backup drive that didn't finish couldn't be undone yet; it is tried again.",
                    json!({"destination": id}),
                );
                return Err(Left::Remnants);
            }
            Some(true) => {
                tracing::warn!(
                    destination = id,
                    "an undone add's repository holds a backup: its folders are left as they are"
                );
                return Ok(true);
            }
            Some(false) => {}
        }
        let (root, owned, repo_id) = (volume.root.clone(), mark.id.clone(), mark.repo_id.clone());
        let existed = mark.existed;
        if !blocking(move || adding::undo(&root, &owned, Some(&repo_id), existed)).await {
            tracing::warn!(
                destination = id,
                "an undone add's folders can't all be removed; they are tried again soon"
            );
            let diagnostics = self.diagnostics();
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                Op::new("backup.undo_add", id),
                "An add of a backup drive that didn't finish couldn't be undone yet; it is tried again.",
                json!({"destination": id}),
            );
            return Err(Left::Remnants);
        }
        Ok(true)
    }

    /// A new drive a stopped core left marked, decided ([`Backups::undo_left`]): kept, its mark
    /// goes, a key still pending with it (the add stood, so its stored `ok` is its answer);
    /// undone, its mark goes once its add's key is released, else it stays, flagged as done
    /// with, for the workspace's open that releases the key ([`records::drive_undone`]). Either
    /// way it is unhidden and announced. A live undo's settled sheet ([`Backups::add_state`])
    /// says it stood once it is kept.
    async fn decided(&self, id: &str, undone: bool) {
        self.add_undone(id);
        if undone {
            if let Err(e) = records::drive_undone(self.states.suite(), id).await {
                tracing::error!(
                    destination = id,
                    kind = e.kind(),
                    "an undone add's mark can't be recorded as done with; the next start checks it again"
                );
                let diagnostics = self.diagnostics();
                diagnostics.report(
                    &codes::CORE_UPKEEP_FAILED,
                    Op::new("backup.flag_mark", id),
                    "That an undone add of a backup drive is over couldn't be written down; the core's next start looks at it again.",
                    json!({"destination": id, "error": e.kind()}),
                );
            } else {
                self.mark_flagged(id);
            }
            self.unhide(id);
        } else {
            // Kept: the add stands, whatever its live undo settled.
            if let Some(sheet) = self
                .settled_sheets
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_mut(id)
            {
                sheet.stood = true;
            }
            // Its stored `ok` is right again, so a retry with its key gets it.
            self.held_keys
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|(_, _, held, _)| held != id);
            self.forget_unseen(id).await;
        }
        self.changed(Some(id), None, None).await;
    }

    /// Whether the repository the add `mark` made on the drive at `root` holds a backup, `None`
    /// when that can't be read (nothing is undone on it). No repository folder holds none.
    /// Else it holds one when its `snapshots` folder holds any file (read without the
    /// password; no such folder holds none), or else when restic lists one (`snapshots`, stale
    /// lock: `unlock`, one retry). With no password's entry (the add stopped before it saved
    /// one, or the destination was removed) restic can't be asked, and the folder answers.
    async fn holds_a_backup(&self, mark: &records::Unseen, root: &Path) -> Option<bool> {
        let repo = root.join(BACKUPS_FOLDER).join(&mark.repo_id);
        let files = {
            let repo = repo.clone();
            blocking(move || snapshot_files(&repo)).await
        };
        match files {
            SnapshotFiles::NoRepository => return Some(false),
            SnapshotFiles::Some => return Some(true),
            SnapshotFiles::Unreadable => return None,
            SnapshotFiles::None => {}
        }
        match self.shared.secrets.get(&entry(&mark.id)) {
            Ok(Some(_)) => {}
            Ok(None) => return Some(false),
            Err(_) => return None,
        }
        let operation = self.shared.operations.open(&mark.id, None);
        let restic = self.restic(RepoAddr::Folder(repo), &mark.id, &operation);
        let (outcome, found) = blocking(move || {
            let mut found = Vec::new();
            let outcome = restic.run_unlocking(&["snapshots"], |m| {
                if let Message::Snapshots(s) = m {
                    found = s;
                }
            });
            (outcome, found)
        })
        .await;
        drop(operation);
        (outcome == restic::Outcome::Ok).then_some(!found.is_empty())
    }

    /// Lists the destination `id` again ([`Backups::records`]).
    fn unhide(&self, id: &str) {
        self.unseen_hidden
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|h| h != id);
        self.unseen_left
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(h, _)| h != id);
    }

    // -----------------------------------------------------------------------------------------
    // lil backup reconnect: backup/reconnectable and backup/reconnect
    // -----------------------------------------------------------------------------------------

    /// What refuses `backup/reconnectable` and `backup/reconnect` before anything is read, as
    /// it refuses `backup.destination_add` (one password covers every repository, and a drive
    /// left checking may keep its own): marks this start couldn't read, a drive a stopped core
    /// left marked that is still checked, and a run or restore that is out.
    fn reconnect_refusal(&self, trace_id: &str) -> Option<ErrorBody> {
        if self.marks_unread.load(Ordering::SeqCst) {
            return Some(ErrorBody::new(
                &codes::BACKUP_DESTINATION_MISSING,
                MARKS_UNREAD,
                trace_id,
            ));
        }
        if let Some(refused) = self.still_checking(None, true, trace_id) {
            return Some(refused);
        }
        if let Some(refused) = self.sheet_wait(trace_id) {
            return Some(refused);
        }
        self.busy_now().then(|| self.busy(trace_id))
    }

    /// Whether the password this PC holds for `record`, whose repository is the folder `repo`,
    /// may not open it: no entry, restic's exit code 12, or 11 (locked), from a `snapshots`
    /// probe that writes nothing to the repository (no `unlock`). `false` when it opens, or
    /// when that can't be told.
    async fn password_fails(&self, record: &Record, repo: PathBuf) -> bool {
        match self.shared.secrets.get(&entry(&record.id)) {
            Ok(Some(_)) => {}
            Ok(None) => return true,
            Err(_) => return false,
        }
        let operation = self.shared.operations.open(&record.id, None);
        let restic = self.probe(RepoAddr::Folder(repo), &record.id, &operation);
        let outcome = blocking(move || restic.run(&["snapshots"], |_| {})).await;
        drop(operation);
        matches!(
            outcome,
            restic::Outcome::WrongPassword | restic::Outcome::Locked
        )
    }

    /// The repositories `lil backup reconnect` can offer (Appendix L "`lil backup`"), each with
    /// its volume and the destination here that names it, if any: on every connected volume
    /// that holds no destination here (hidden ones included, as an add refuses that drive),
    /// each repository whose marker no destination here names; and each that a destination
    /// here names, on that destination's own volume, whose password on this PC may not open it.
    /// A marker a destination names on another volume (a copied folder) is not offered.
    async fn offered(
        &self,
        trace_id: &str,
    ) -> Result<Vec<(Volume, Marker, Option<Record>)>, ErrorBody> {
        let records = self.all_records(trace_id)?;
        let hidden = self.hidden();
        let mut offered = Vec::new();
        for volume in self.volumes().await {
            let taken = records
                .iter()
                .any(|r| r.volume_guid.eq_ignore_ascii_case(&volume.guid));
            let on = volume.clone();
            let markers = blocking(move || drive::repositories_on(&on)).await;
            for marker in markers {
                match named_by(&records, &marker) {
                    None if !taken => offered.push((volume.clone(), marker, None)),
                    None => {}
                    Some(r)
                        if r.volume_guid.eq_ignore_ascii_case(&volume.guid)
                            && !hidden.contains(&r.id) =>
                    {
                        let repo = volume.root.join(BACKUPS_FOLDER).join(&marker.repo_id);
                        if self.password_fails(r, repo).await {
                            offered.push((volume.clone(), marker, Some(r.clone())));
                        }
                    }
                    Some(_) => {}
                }
            }
        }
        Ok(offered)
    }

    /// `backup/reconnectable` (Appendix D; Appendix L "`lil backup`"): the repositories
    /// [`Backups::offered`] lists, one entry each, under the destinations' lock so no add is
    /// half made meanwhile. The router has checked the caller.
    pub async fn reconnectable(
        &self,
        trace_id: &str,
    ) -> Result<BackupReconnectableResult, ErrorBody> {
        // A run, restore or another reconnect out is refused at once, never waited for behind
        // the destinations' lock a reconnect holds.
        if self.busy_now() {
            return Err(self.busy(trace_id));
        }
        if let Some(refused) = self.sheet_wait(trace_id) {
            return Err(refused);
        }
        let _changing = self.changing.lock().await;
        if let Some(refused) = self.reconnect_refusal(trace_id) {
            return Err(refused);
        }
        let drives = self
            .offered(trace_id)
            .await?
            .into_iter()
            .map(|(volume, marker, _)| ReconnectableDrive {
                label: volume_label(&volume),
                volume_guid: volume.guid,
                repo_id: marker.repo_id,
                root: volume.root.display().to_string(),
                made: marker.created,
            })
            .collect();
        Ok(BackupReconnectableResult { drives })
    }

    /// `backup/reconnect {volume_guid, repo_id, password}` (Appendix D; Appendix L "The
    /// password", "`lil backup`"), under the destinations' lock, after the refusals of
    /// [`Backups::reconnect_refusal`], holding the backup lock throughout as a restore does, so
    /// a run started meanwhile is `backup.busy`. A password without a recovery sheet's shape
    /// is `backup.wrong_password` before restic runs. A drive that holds a destination here
    /// whose repository isn't `repo_id` is refused in an add's words (`params.invalid`). The
    /// repository is one [`Backups::offered`] lists, found by its volume's GUID and its marker,
    /// never a drive letter; else `backup.destination_missing`. Nothing is written until restic
    /// has opened it with the password, which is held in memory for its operation only
    /// (`snapshots`, a stale lock unlocked once: up to three restic calls, each within
    /// [`restic::PROBE_LIMIT`]): exit code 12
    /// is `backup.wrong_password`, another failure `backup.tool`. With another destination whose
    /// password this PC holds, the password must be that one (`backup.password_differs`). Then
    /// a new destination's record is saved (its `marker` the marker's id, its label the
    /// volume's) and its password's entry, the record removed again if the entry fails; a
    /// destination already here keeps its record and gets the password as its entry. The
    /// password is never logged; the log names the destination only.
    pub async fn reconnect(
        &self,
        volume_guid: &str,
        repo_id: &str,
        typed: &str,
        trace_id: &str,
    ) -> Result<BackupReconnectResult, ErrorBody> {
        // A run, restore or another reconnect out is refused at once, never waited for behind
        // the destinations' lock a reconnect holds.
        if self.busy_now() {
            return Err(self.busy(trace_id));
        }
        if let Some(refused) = self.sheet_wait(trace_id) {
            return Err(refused);
        }
        let _changing = self.changing.lock().await;
        if let Some(refused) = self.reconnect_refusal(trace_id) {
            return Err(refused);
        }
        let _lock = self
            .shared
            .lock
            .try_take_for_reconnect()
            .ok_or_else(|| self.busy(trace_id))?;
        let password = secret::from_sheet(typed);
        if !secret::sheet_shaped(&password) {
            return Err(ErrorBody::new(
                &codes::BACKUP_WRONG_PASSWORD,
                RECONNECT_NOT_A_SHEET_PASSWORD,
                trace_id,
            ));
        }
        if self
            .all_records(trace_id)?
            .iter()
            .any(|r| r.volume_guid.eq_ignore_ascii_case(volume_guid) && r.repo_id != repo_id)
        {
            return Err(invalid(DRIVE_TAKEN, trace_id));
        }
        let Some((volume, marker, named)) = self
            .offered(trace_id)
            .await?
            .into_iter()
            .find(|(v, m, _)| v.guid.eq_ignore_ascii_case(volume_guid) && m.repo_id == repo_id)
        else {
            return Err(ErrorBody::new(
                &codes::BACKUP_DESTINATION_MISSING,
                RECONNECT_NOTHING_FOUND,
                trace_id,
            ));
        };
        let records = self.all_records(trace_id)?;
        let id = match &named {
            Some(r) => r.id.clone(),
            None => records::new_id(&records, &self.marked_ids(trace_id).await?),
        };
        let repo = volume.root.join(BACKUPS_FOLDER).join(&marker.repo_id);
        let operation = self.shared.operations.open(&id, Some(password.clone()));
        let restic = self.probe(RepoAddr::Folder(repo), &id, &operation);
        let outcome = blocking(move || restic.run_unlocking(&["snapshots"], |_| {})).await;
        drop(operation);
        match outcome {
            restic::Outcome::Ok => {}
            restic::Outcome::WrongPassword => {
                tracing::info!(destination = %id, "a reconnect's password doesn't open the backups; nothing was changed");
                return Err(ErrorBody::new(
                    &codes::BACKUP_WRONG_PASSWORD,
                    RECONNECT_WRONG_PASSWORD,
                    trace_id,
                ));
            }
            restic::Outcome::NoRepo => {
                return Err(ErrorBody::new(
                    &codes::BACKUP_DESTINATION_MISSING,
                    RECONNECT_NOTHING_FOUND,
                    trace_id,
                ));
            }
            other => {
                let label = named
                    .as_ref()
                    .map_or_else(|| volume_label(&volume), |r| r.label.clone());
                return Err(restic_error(other, &label, trace_id).unwrap_or_else(|| {
                    run::tool_error(&restic::Failure::new(End::Other, ""), &label, trace_id)
                }));
            }
        }
        // One password for every repository: the other destinations' (the first in
        // `suite.toml`'s order whose password this PC holds). A hidden one (an add not yet
        // acknowledged, or being undone) isn't one of them: its password may never stand.
        let hidden = self.hidden();
        for other in records
            .iter()
            .filter(|r| r.id != id && !hidden.contains(&r.id))
        {
            match self.shared.secrets.get(&entry(&other.id)) {
                Ok(Some(held)) if held == password => break,
                Ok(Some(_)) => {
                    tracing::info!(destination = %id, "a reconnect's password differs from the other destinations'; nothing was changed");
                    return Err(ErrorBody::new(
                        &codes::BACKUP_PASSWORD_DIFFERS,
                        RECONNECT_PASSWORD_DIFFERS,
                        trace_id,
                    ));
                }
                Ok(None) => {}
                Err(e) => {
                    return Err(ErrorBody::new(
                        &codes::STORE_IO,
                        format!(
                            "The backup password can't be read from Credential Manager: {}",
                            e.0
                        ),
                        trace_id,
                    ));
                }
            }
        }
        let saved_entry = |e: secret::StoreError| {
            ErrorBody::new(
                &codes::STORE_IO,
                format!(
                    "The backup password can't be saved in Credential Manager: {}",
                    e.0
                ),
                trace_id,
            )
        };
        let (label, added) = match named {
            Some(record) => {
                self.shared
                    .secrets
                    .set(&entry(&id), &password)
                    .map_err(saved_entry)?;
                (record.label, false)
            }
            None => {
                let label = volume_label(&volume);
                let record = Record {
                    id: id.clone(),
                    label: label.clone(),
                    created: lil_schema::time::rfc3339(self.now()),
                    repo_id: marker.repo_id.clone(),
                    volume_guid: volume.guid.clone(),
                    marker: marker.id.clone(),
                    path: records::repository_path(&marker.repo_id),
                };
                records::add(&self.env, &record, &self.fp)
                    .await
                    .map_err(|e| e.to_error(trace_id))?;
                if let Err(e) = self.shared.secrets.set(&entry(&id), &password) {
                    if let Err(e) = records::remove(&self.env, &id, &self.fp).await {
                        tracing::error!(destination = %id, code = %e.code(), "a reconnected destination whose password couldn't be saved couldn't be forgotten");
                        let diagnostics = self.diagnostics();
                        diagnostics.report(
                            &codes::CORE_UPKEEP_FAILED,
                            Op::new("backup.forget_destination", &id),
                            "A backup drive that couldn't be reconnected stays in the list of backup drives, because it couldn't be taken out of it.",
                            json!({"destination": id}),
                        );
                    }
                    return Err(saved_entry(e));
                }
                (label, true)
            }
        };
        drop(password);
        tracing::info!(destination = %id, added, "a backup drive was reconnected");
        self.changed(Some(&id), None, None).await;
        Ok(BackupReconnectResult {
            destination: id,
            label,
            added,
        })
    }

    // -----------------------------------------------------------------------------------------
    // workspace.doctor's backup checks
    // -----------------------------------------------------------------------------------------

    /// The backup drives the checks look at, by destination id (`backup.drive.<id>`), or `None`
    /// when the list of them can't be read.
    pub(crate) fn doctor_drives(&self) -> Option<Vec<String>> {
        let records = records::read(&self.env).ok()?;
        let shown = self.visible(records);
        Some(shown.into_iter().map(|(r, _)| r.id).collect())
    }

    /// `lil doctor`'s backup checks (Appendix L "`lil doctor`'s backup checks"), as
    /// `(id, state, detail)`: `backup.restic`, then `backup.destinations` when there is no
    /// destination, one `backup.drive.<destination id>` per destination, and `backup.age`, the
    /// newest backup of `workspace` (the doctor's) on any of them. A drive's repository is
    /// opened with `snapshots` (its operation open, a stale lock unlocked once), except while a
    /// run or restore is out. No path is in any detail.
    pub(crate) async fn doctor_checks(&self, workspace: &str) -> Vec<DoctorLine> {
        let mut checks = vec![self.restic_check().await];
        let shown = match records::read(&self.env) {
            Ok(records) => self.visible(records),
            Err(why) => {
                checks.push(destinations_unread(&why));
                return checks;
            }
        };
        if shown.is_empty() {
            checks.push((
                "backup.destinations".to_string(),
                "warning",
                NO_DRIVE_YET.to_string(),
            ));
        }
        let volumes = self.volumes().await;
        let mut history = Vec::new();
        for (record, checking) in shown {
            let learned = self.learned_of(&record).await;
            history.push((record.id.clone(), learned.is_some()));
            checks.push(
                self.drive_line(&record, checking, learned.as_ref(), &volumes)
                    .await,
            );
        }
        checks.push(self.age_check(workspace, history).await);
        checks
    }

    /// The backup check `id` alone (`diagnostics.check_run`, or by itself), which opens no other
    /// drive; `age_of` is the workspace whose newest backup `backup.age` is about, and `None` for
    /// every other check. `backup.destinations`, which `workspace.doctor` leaves out while there is
    /// a drive, is `ok` then, saying so; the check of a drive that isn't listed looks at nothing,
    /// so it is `skipped`.
    pub(crate) async fn doctor_check(&self, id: &str, age_of: Option<&str>) -> DoctorLine {
        if id == "backup.restic" {
            return self.restic_check().await;
        }
        let line = |state, detail: &str| (id.to_string(), state, detail.to_string());
        let shown = match records::read(&self.env) {
            Ok(records) => self.visible(records),
            Err(why) if id == "backup.destinations" => return destinations_unread(&why),
            Err(why) => {
                let why = why.words();
                return line("skipped", &format!("this wasn't checked: {why}; skipped"));
            }
        };
        if id == "backup.destinations" {
            return match shown.is_empty() {
                true => line("warning", NO_DRIVE_YET),
                false => line("ok", "backups: the list of backup drives can be read"),
            };
        }
        if let Some(workspace) = age_of {
            let mut history = Vec::new();
            for (record, _) in shown {
                let read = self.learned_of(&record).await.is_some();
                history.push((record.id, read));
            }
            return self.age_check(workspace, history).await;
        }
        let drive = id.strip_prefix(DRIVE_CHECK);
        let Some((record, checking)) = shown.into_iter().find(|(r, _)| drive == Some(&r.id)) else {
            return line("skipped", "this backup drive was removed; skipped");
        };
        let learned = self.learned_of(&record).await;
        let volumes = self.volumes().await;
        self.drive_line(&record, checking, learned.as_ref(), &volumes)
            .await
    }

    /// `backup.restic`: the tool against its pin.
    async fn restic_check(&self) -> DoctorLine {
        let (exe, pin) = (self.setup.restic_exe.clone(), self.setup.restic_pin.clone());
        let version = pin.version.clone();
        let (state, found) = match blocking(move || pin::check(&exe, &pin)).await {
            pin::ExeState::Matches => ("ok", format!("restic {version}, matching its pin")),
            pin::ExeState::Missing => ("problem", pin::MISSING.to_string()),
            pin::ExeState::Mismatch => ("problem", pin::MISMATCH.to_string()),
            pin::ExeState::Unreadable => ("problem", pin::UNREADABLE.to_string()),
            pin::ExeState::Linked => ("problem", pin::LINKED.to_string()),
        };
        let detail = format!("backup tool: {found}");
        ("backup.restic".to_string(), state, detail)
    }

    /// What `record`'s runs learned; `None`, logged, when it can't be read.
    async fn learned_of(&self, record: &Record) -> Option<records::Learned> {
        let read = match self.fp.hit("backup.learned_read") {
            Ok(()) => records::learned(self.states.suite(), &record.id).await,
            Err(e) => Err(StateError::Io(e.to_string())),
        };
        read.map_err(|e| {
            tracing::warn!(destination = %record.id, kind = e.kind(), "what this backup drive's runs learned can't be read");
        })
        .ok()
    }

    /// `backup.drive.<destination id>`, with what its runs `learned` (`None`: it can't be read).
    async fn drive_line(
        &self,
        record: &Record,
        checking: bool,
        learned: Option<&records::Learned>,
        volumes: &[Volume],
    ) -> DoctorLine {
        let (state, detail) = match learned {
            None => ("problem", DOCTOR_HISTORY_UNREAD.to_string()),
            Some(_) if checking => (
                "warning",
                "LILITH is checking this drive's backups".to_string(),
            ),
            Some(learned) => self.drive_check(record, learned, volumes).await,
        };
        (
            format!("{DRIVE_CHECK}{}", record.id),
            state,
            format!("backup drive {}: {detail}", record.label),
        )
    }

    /// `backup.age`: the newest backup of `workspace` on any of the drives of `history`, each
    /// with whether what its runs learned could be read.
    async fn age_check(&self, workspace: &str, history: Vec<(String, bool)>) -> DoctorLine {
        let mut newest_ok = None;
        let mut unread = false;
        for (id, read) in history {
            if !read {
                unread = true;
                continue;
            }
            match records::workspace_ok(self.states.suite(), &id, workspace).await {
                Ok(at) => newest_ok = newest_ok.max(at),
                Err(e) => {
                    tracing::warn!(destination = %id, kind = e.kind(), "this workspace's backups to the drive can't be read");
                    unread = true;
                }
            }
        }
        let now = self.now();
        let (state, found) = match newest_ok {
            _ if unread => ("problem", DOCTOR_HISTORY_UNREAD.to_string()),
            None => ("warning", "none yet".to_string()),
            Some(at) if now - at >= status::WARN_AFTER_SECS => (
                "warning",
                format!("{} days ago; back up now", (now - at) / 86_400),
            ),
            Some(at) => ("ok", status::when(now - at)),
        };
        let detail = format!("last backup: {found}");
        ("backup.age".to_string(), state, detail)
    }

    /// One destination's doctor line, its state and the words after its label.
    async fn drive_check(
        &self,
        record: &Record,
        learned: &records::Learned,
        volumes: &[Volume],
    ) -> (&'static str, String) {
        let check_failed = || {
            let message = learned
                .check_message
                .as_deref()
                .or_else(|| learned.last_run.as_ref().and_then(|r| r.message.as_deref()))
                .map(doctor_words)
                .unwrap_or_default();
            (
                "problem",
                format!(
                    "its last check found a problem: {message}; back up again to check it again"
                ),
            )
        };
        let repo = match drive::find(&record.drive(), volumes) {
            Found::Imposter => {
                return (
                    "problem",
                    "the drive that holds its backups isn't the one that was added, so nothing \
                     is written to it"
                        .to_string(),
                );
            }
            Found::Absent => return ("warning", "not connected".to_string()),
            Found::Here(repo) => repo,
        };
        if !matches!(self.shared.secrets.get(&entry(&record.id)), Ok(Some(_))) {
            return ("problem", DOCTOR_WRONG_PASSWORD.to_string());
        }
        if self.busy_now() {
            // Not looked at, so neither a problem nor a pass.
            let detail = if self.shared.lock.reconnecting() {
                "connected; its backups aren't opened while LILITH reconnects a backup drive"
            } else {
                "connected; its backups aren't opened while a backup or a restore runs"
            };
            return ("skipped", detail.to_string());
        }
        let operation = self.shared.operations.open(&record.id, None);
        let restic = self.probe(RepoAddr::Folder(repo), &record.id, &operation);
        let outcome = blocking(move || restic.run_unlocking(&["snapshots"], |_| {})).await;
        drop(operation);
        match outcome {
            restic::Outcome::Ok => {}
            restic::Outcome::WrongPassword => {
                return ("problem", DOCTOR_WRONG_PASSWORD.to_string());
            }
            other => {
                let message = restic_error(other, &record.label, "")
                    .map(|e| doctor_words(&e.message))
                    .unwrap_or_default();
                return ("problem", format!("its backups can't be read: {message}"));
            }
        }
        if learned.check_failed {
            return check_failed();
        }
        let cleanup = learned.last_run.as_ref().filter(|r| {
            matches!(
                r.failed_step,
                Some(records::Step::Retention | records::Step::Prune)
            )
        });
        if let Some(run) = cleanup {
            return (
                "warning",
                format!(
                    "old backups couldn't be removed: {}",
                    doctor_words(run.message.as_deref().unwrap_or_default())
                ),
            );
        }
        ("ok", "connected, and its backups open".to_string())
    }

    /// The refusal ([`still_checking_message`], `backup.destination_missing`) for a new drive a
    /// stopped core left marked that this start hasn't undone or kept yet: `id`, or else the
    /// first; `None` when there is none. It names the drive by its record's label; one whose
    /// record is gone is skipped, and while the list can't be read the words name no drive
    /// ([`LEFT_UNREADABLE`]). One found away whose drive was connected at the retries' last look
    /// ([`Backups::away_here`], at most [`Setup::away_poll`] ago) is said to be checked, as it
    /// is at that retry, never to be connected. Nothing here reads the volumes.
    fn still_checking(&self, id: Option<&str>, adding: bool, trace_id: &str) -> Option<ErrorBody> {
        let (left, label) = self
            .left()
            .into_iter()
            .filter(|(l, _)| id.is_none_or(|id| id == l))
            .find_map(|(id, left)| match left {
                // No record: nothing to name or remove, and nothing refused for it.
                Left::Remnants | Left::RemnantsAway => None,
                Left::Unreadable => Some((left, String::new())),
                _ => match records::find(&self.env, &id) {
                    Ok(Some(record)) => Some((self.seen_away(&id, left), record.label)),
                    Ok(None) => None,
                    // No label can be read: the words name no drive (the pass, or the retry,
                    // reads the list again).
                    Err(_) => Some((Left::Unreadable, String::new())),
                },
            })?;
        Some(ErrorBody::new(
            &codes::BACKUP_DESTINATION_MISSING,
            still_checking_message(&label, left, adding),
            trace_id,
        ))
    }

    /// `left` as [`Backups::still_checking`] words it: one found away whose drive was connected
    /// at the retries' last look is being checked.
    fn seen_away(&self, id: &str, left: Left) -> Left {
        let here = self
            .away_here
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|h| h == id);
        if left == Left::Away && here {
            Left::Checking
        } else {
            left
        }
    }

    /// Releases the idempotency key of the add `mark` names, where this core can do it at once:
    /// in the suite `state.db`, or through the open `state.db` of its workspace while this core
    /// has that workspace open read-write. Any other workspace's key is [`Release::Pending`]:
    /// this core never touches the `state.db` of a workspace it doesn't have open read-write.
    /// A workspace no longer registered can't be reached by a call: its key is left to expire.
    /// [`Release::Failed`] when the database can't forget the row, or the fail point
    /// `backup.key_release` errs.
    async fn release_key(&self, hub: &WorkspaceHub, mark: &records::Unseen) -> Release {
        let state = if mark.workspace == lil_protocol::NO_WORKSPACE {
            None
        } else if crate::workspace::registered_ref(&self.env, &mark.workspace).is_none() {
            return Release::Done;
        } else {
            let open = hub
                .opened()
                .into_iter()
                .find(|o| o.ws.id == mark.workspace && o.access == Access::ReadWrite);
            let Some(open) = open else {
                return Release::Pending;
            };
            Some(open.state.clone())
        };
        let forgot = self.fp.hit("backup.key_release").is_ok()
            && match &state {
                None => self.states.suite().idem_forget(&mark.scope, &mark.key),
                Some(state) => state.idem_forget(&mark.scope, &mark.key),
            }
            .await
            .is_ok();
        if forgot {
            self.diagnostics().settled(
                &codes::CORE_UPKEEP_FAILED,
                Op::new("backup.release_key", &mark.id),
            );
            Release::Done
        } else {
            tracing::warn!(destination = %mark.id, "an undone add's key can't be released yet; it is tried again soon");
            let diagnostics = self.diagnostics();
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                Op::new("backup.release_key", &mark.id),
                "An undone add of a backup drive couldn't be cleared up yet, so asking for the same add again is refused meanwhile.",
                json!({"destination": mark.id}),
            );
            Release::Failed
        }
    }

    /// The keys hook of the workspace hub ([`crate::workspace::KeysHook`]), as a read-write
    /// open of the workspace `workspace` starts, before it serves anything, and again every
    /// [`Setup::left_retry`] while it is open ([`Backups::retry_keys`]): releases, through its
    /// own `state.db`, each key still pending there of a new drive's add undone while it wasn't
    /// open read-write here, and records it released, which drops a mark whose drive is done
    /// with. A key that can't be released (the fail point `backup.key_release` erring too) is
    /// held: a retry with it is refused ([`Backups::refuse_replay`]). Marks that can't be read
    /// (the fail point `backup.unseen_read` too) leave every stored add's replay in that
    /// workspace refused, with [`KEYS_UNKNOWN`], till a read succeeds. Nothing here fails the
    /// open.
    pub async fn release_pending(&self, workspace: &str, state: &StateDb) {
        let suite = self.states.suite();
        let read = match self.fp.hit("backup.unseen_read") {
            Ok(()) => records::unseen(suite).await.ok(),
            Err(_) => None,
        };
        let Some(marks) = read else {
            tracing::error!(
                workspace,
                "the new backup drives' marks can't be read as a workspace opens; a retry of an add there is refused till they can"
            );
            let diagnostics = self.diagnostics();
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                Op::of("backup.read_marks"),
                "Which backup drives are still being added couldn't be read.",
                json!({"workspace": workspace}),
            );
            let mut blind = self.blind.lock().unwrap_or_else(PoisonError::into_inner);
            if !blind.iter().any(|b| b == workspace) {
                blind.push(workspace.to_string());
            }
            return;
        };
        self.diagnostics()
            .passed(&codes::CORE_UPKEEP_FAILED, Op::of("backup.read_marks"));
        for mark in marks
            .iter()
            .filter(|m| m.workspace == workspace && !m.key_released)
        {
            let forgot = self.fp.hit("backup.key_release").is_ok()
                && state.idem_forget(&mark.scope, &mark.key).await.is_ok();
            if !forgot {
                tracing::warn!(destination = %mark.id, "an undone add's key can't be released as its workspace opens; a retry with it is refused, and it is tried again soon");
                let diagnostics = self.diagnostics();
                diagnostics.report(
                    &codes::CORE_UPKEEP_FAILED,
                    Op::new("backup.release_key", &mark.id),
                    "An undone add of a backup drive couldn't be cleared up yet, so asking for the same add again is refused meanwhile.",
                    json!({"destination": mark.id}),
                );
                let label = records::find(&self.env, &mark.id)
                    .ok()
                    .flatten()
                    .map(|r| r.label);
                let mut held = self
                    .held_keys
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if !held
                    .iter()
                    .any(|(s, k, _, _)| *s == mark.scope && *k == mark.key)
                {
                    held.push((mark.scope.clone(), mark.key.clone(), mark.id.clone(), label));
                }
                continue;
            }
            self.diagnostics().settled(
                &codes::CORE_UPKEEP_FAILED,
                Op::new("backup.release_key", &mark.id),
            );
            self.record_key_released(&mark.id).await;
            self.held_keys
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|(s, k, _, _)| !(*s == mark.scope && *k == mark.key));
            // A test may run code here, once the released key is no longer held.
            let _ = self.fp.hit("backup.key_unheld");
            tracing::info!(destination = %mark.id, "a new backup drive's add key is released in its workspace");
        }
        // Each key that couldn't be released is held by now: the blanket refusal can go.
        self.blind
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|b| b != workspace);
    }

    /// For as long as the core serves, every [`Setup::left_retry`] (as the left drives' retry
    /// of a held key, [`Backups::retry_left`]): while a key is held or a workspace was opened
    /// with the marks unread, each workspace open read-write here is given
    /// [`Backups::release_pending`] again, through its own `state.db`. It ends when `stop` (the
    /// core's drain) is cancelled.
    pub async fn retry_keys(&self, hub: &WorkspaceHub, stop: &CancellationToken) {
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                () = tokio::time::sleep(self.setup.left_retry) => {}
            }
            let pending = !self
                .held_keys
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty()
                || !self
                    .blind
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .is_empty();
            if !pending {
                continue;
            }
            for open in hub.opened() {
                if open.access == Access::ReadWrite {
                    self.release_pending(&open.ws.id, &open.state).await;
                }
            }
        }
    }

    /// "19 December 2026": today's local date.
    fn made_date(&self) -> String {
        let utc = self.clock.utc_now();
        let local = self.now() + i64::from(self.clock.local_offset_secs(utc));
        let date = lil_schema::time::date(local);
        let mut parts = date.split('-');
        let (y, m, d) = (
            parts.next().unwrap_or_default(),
            parts
                .next()
                .and_then(|m| m.parse::<usize>().ok())
                .unwrap_or(1),
            parts
                .next()
                .and_then(|d| d.parse::<u32>().ok())
                .unwrap_or(1),
        );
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
        format!("{d} {} {y}", MONTHS[m.clamp(1, 12) - 1])
    }

    /// `restic init` in a new folder under `<root>\LILITH-Backups\`, named for the repository id
    /// restic reports, with the marker written: the record to save. A step that fails undoes
    /// the earlier ones.
    async fn make_repository(
        &self,
        plan: &AddPlan,
        id: &str,
        password: &Secret,
        existed: bool,
        trace: &str,
    ) -> Result<Record, ErrorBody> {
        let root = plan.volume.root.clone();
        let backups = root.join(BACKUPS_FOLDER);
        let temp = adding::temp_folder(&backups, id);
        let made = {
            let (backups, temp) = (backups.clone(), temp.clone());
            blocking(move || {
                fsops::ensure_dir(&backups).and_then(|()| fsops::create_dir_new(&temp))
            })
            .await
        };
        if let Err(e) = made {
            self.undo(&plan.volume.guid, None, id, existed).await;
            return Err(io_error(
                "The backup folder can't be made on the drive",
                &e,
                trace,
            ));
        }
        let operation = self.shared.operations.open(id, Some(password.clone()));
        let restic = self.restic(RepoAddr::Folder(temp.clone()), id, &operation);
        let (outcome, repo_id) = blocking(move || {
            let mut repo_id = None;
            let outcome = restic.run_unlocking(&["init"], |m| {
                if let Message::Initialized { id } = m {
                    repo_id = Some(id);
                }
            });
            (outcome, repo_id)
        })
        .await;
        drop(operation);
        if let Some(e) = restic_error(outcome, &plan.label, trace) {
            self.undo(&plan.volume.guid, None, id, existed).await;
            return Err(e);
        }
        let Some(repo_id) =
            repo_id.filter(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_hexdigit()))
        else {
            self.undo(&plan.volume.guid, None, id, existed).await;
            return Err(ErrorBody::new(
                &codes::BACKUP_TOOL,
                no_repo_id(&plan.label),
                trace,
            ));
        };
        let created = lil_schema::time::rfc3339(self.now());
        let marker = serde_json::to_vec(&Marker {
            id: id.to_string(),
            repo_id: repo_id.clone(),
            created: created.clone(),
        })
        .expect("a marker serialises");
        let repo = backups.join(&repo_id);
        // The rename first, on its own: until it has worked, a folder named `repo_id` isn't this
        // add's (one already there makes it fail), so the undo leaves it alone.
        let moved = {
            let (temp, repo) = (temp.clone(), repo.clone());
            blocking(move || fsops::move_new(&temp, &repo)).await
        };
        if let Err(e) = moved {
            self.undo(&plan.volume.guid, None, id, existed).await;
            return Err(io_error(
                "The new backups' folder can't be set up on the drive",
                &e,
                trace,
            ));
        }
        let marked = {
            let fp = self.fp.clone();
            blocking(move || {
                fsops::write_new_file(&repo.join(MARKER_FILE), MARKER_TEMP, &marker, &fp)
            })
            .await
        };
        if let Err(e) = marked {
            self.undo(&plan.volume.guid, Some(&repo_id), id, existed)
                .await;
            return Err(io_error(
                "The new backups' folder can't be set up on the drive",
                &e,
                trace,
            ));
        }
        Ok(Record {
            id: id.to_string(),
            label: plan.label.clone(),
            created,
            repo_id: repo_id.clone(),
            volume_guid: plan.volume.guid.clone(),
            marker: id.to_string(),
            path: records::repository_path(&repo_id),
        })
    }

    /// Before an add writes on the drive `volume`, under the destinations' lock: each new drive
    /// a stopped core (or a live undo) left marked on that drive whose record is gone (none in
    /// `saved`) is finished first ([`Backups::undo_left`]), so no folder of the earlier add is
    /// still there beside the new destination's. One that can't be finished, or whose add's key
    /// isn't released yet ([`Left::Held`]: its drive is left as it is till then), refuses the
    /// add with [`REMNANTS`]; so do marks that can't be read while any left drive has no
    /// record. The left drives' retry finishes them meanwhile.
    async fn clear_remnants(
        &self,
        volume: &Volume,
        saved: &[Record],
        trace_id: &str,
    ) -> Result<(), ErrorBody> {
        let refused = || ErrorBody::new(&codes::BACKUP_BUSY, REMNANTS, trace_id);
        let recordless: Vec<(String, Left)> = self
            .left()
            .into_iter()
            .filter(|(id, _)| !saved.iter().any(|r| r.id == *id))
            .collect();
        if recordless.is_empty() {
            return Ok(());
        }
        let Ok(marks) = records::unseen(self.states.suite()).await else {
            tracing::warn!(
                answered = true,
                "the new backup drives left checking can't be read; the add is refused"
            );
            return Err(refused());
        };
        let volumes = [volume.clone()];
        for mark in marks.iter().filter(|m| {
            !m.removed
                && m.volume_guid.eq_ignore_ascii_case(&volume.guid)
                && recordless.iter().any(|(id, _)| *id == m.id)
        }) {
            let id = mark.id.as_str();
            if recordless
                .iter()
                .any(|(l, left)| l == id && *left == Left::Held)
            {
                return Err(refused());
            }
            match self.undo_left(mark, &volumes).await {
                Ok(undone) => self.decided(id, undone).await,
                Err(left) => {
                    self.set_left(id, left);
                    return Err(refused());
                }
            }
        }
        Ok(())
    }

    /// Whether a new drive left marked whose record is gone (none in `saved`) is on the drive
    /// `volume`, read with no lock held; `true` too when the marks can't be read, so
    /// [`Backups::clear_remnants`] decides (and refuses).
    async fn remnants_on(&self, volume: &Volume, saved: &[Record]) -> bool {
        let recordless: Vec<String> = self
            .left()
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| !saved.iter().any(|r| r.id == *id))
            .collect();
        if recordless.is_empty() {
            return false;
        }
        records::unseen(self.states.suite())
            .await
            .map_or(true, |marks| {
                marks.iter().any(|m| {
                    !m.removed
                        && m.volume_guid.eq_ignore_ascii_case(&volume.guid)
                        && recordless.contains(&m.id)
                })
            })
    }

    /// The ids of the new drives' marks ([`records::Unseen`]), which a new destination id
    /// never takes ([`records::new_id`]).
    async fn marked_ids(&self, trace_id: &str) -> Result<Vec<String>, ErrorBody> {
        records::unseen(self.states.suite())
            .await
            .map(|marks| marks.into_iter().map(|m| m.id).collect())
            .map_err(|e| state_error(&e, trace_id))
    }

    /// Removes the folders the add `id` made on the drive of the volume `volume_guid`
    /// ([`adding::undo`]): its temporary folder, its repository folder `repo_id` once it got
    /// that far, and `LILITH-Backups` when the add made it (`!existed`) and it is empty, never
    /// another repository. The drive is looked up again by its GUID among the volumes connected
    /// now ([`volume_here`]), never by the mount path the add saw, which another drive may have
    /// taken since: with its drive away nothing is removed on any drive.
    async fn undo(
        &self,
        volume_guid: &str,
        repo_id: Option<&str>,
        id: &str,
        existed: bool,
    ) -> Folders {
        let volumes = self.volumes().await;
        let Some(volume) = volume_here(&volumes, volume_guid) else {
            tracing::warn!(
                destination = id,
                "an undone backup drive add's folders are left on its drive, which isn't connected"
            );
            return Folders::Away;
        };
        let (root, repo_id, owned) = (volume.root, repo_id.map(str::to_string), id.to_string());
        if blocking(move || adding::undo(&root, &owned, repo_id.as_deref(), existed)).await {
            Folders::Gone
        } else {
            tracing::warn!(
                destination = id,
                "a failed backup drive add couldn't remove its new folder"
            );
            let diagnostics = self.diagnostics();
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                Op::new("backup.undo_add", id),
                "The new folder of a backup drive that couldn't be added is still on the drive.",
                json!({"destination": id}),
            );
            Folders::Stay
        }
    }

    /// Leaves the new drive `id`, its mark kept, to the left drives' retry as `remnant`
    /// ([`Left::Remnants`] or [`Left::RemnantsAway`]): it finishes the undo's folders, and its
    /// entry, as a start's undo with no record ([`Backups::undo_left`]).
    fn set_remnant(&self, id: &str, remnant: Left) {
        let mut left = self
            .unseen_left
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match left.iter_mut().find(|(l, _)| l == id) {
            Some(entry) => entry.1 = remnant,
            None => left.push((id.to_string(), remnant)),
        }
    }

    /// After an add that made the password failed (`fresh`) and undid what it made: its mark
    /// goes once its folders are gone ([`Backups::forget_unseen`]); while they stay, its mark
    /// stays and the left drives' retry finishes them ([`Backups::set_remnant`]).
    async fn undone_add(&self, id: &str, folders: Folders) {
        match folders {
            Folders::Gone => self.forget_unseen(id).await,
            Folders::Away => self.set_remnant(id, Left::RemnantsAway),
            Folders::Stay => self.set_remnant(id, Left::Remnants),
        }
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
        if let Err(e) = self.shared.secrets.remove(&entry(&record.id)) {
            tracing::warn!(destination = %record.id, error = %e.0, "a removed backup destination's password entry couldn't be removed");
            let diagnostics = self.diagnostics();
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                Op::new("backup.remove_password", &record.id),
                "The password of a backup drive you removed is still in Windows' Credential Manager, because it couldn't be removed.",
                json!({"destination": record.id}),
            );
        } else {
            self.diagnostics().settled(
                &codes::CORE_UPKEEP_FAILED,
                Op::new("backup.remove_password", &record.id),
            );
        }
        self.diagnostics().settled(
            &codes::CORE_UPKEEP_FAILED,
            Op::new("backup.forget_destination", &record.id),
        );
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

// ---------------------------------------------------------------------------------------------
// backup.restore
// ---------------------------------------------------------------------------------------------

/// What a `backup.restore` call checked, for its job: the job's arguments carry only the token
/// of the slot that holds it, so no path is in the job's row (Appendix L "Paths").
struct Prepared {
    destination: String,
    label: String,
    backup_id: String,
    backup_time: String,
    workspace_id: Option<String>,
    map: StageMap,
    /// The backup's stage folder, as restic names it.
    stage: String,
    what: restore::What,
    includes: Vec<restore::Include>,
    to: PathBuf,
}

/// What the restore slot holds from the call to its job (module docs, "The restore's lock").
struct RestoreSlot {
    token: u64,
    guard: BackupGuard,
    prepared: Prepared,
}

/// The job's arguments: no path, no secret.
#[derive(Debug, Serialize, Deserialize)]
struct RestoreJobArgs {
    destination: String,
    /// The restore slot's token.
    token: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct WhatArgs {
    /// `workspace`, `project`, `asset` or `file`.
    kind: String,
    /// A project's slug, or `<project slug>/<asset id>` for an asset.
    #[serde(default)]
    r#ref: Option<String>,
    /// A file's workspace-relative path.
    #[serde(default)]
    path: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RestoreArgs {
    destination: String,
    backup_id: String,
    what: WhatArgs,
    /// An absolute folder that doesn't exist yet or is empty.
    to: String,
}

/// The job's result (Appendix L "Restore"); `folder` and `mismatched` reach `ui:*` and `cli`
/// callers only ([`crate::jobs::record::OWNER_ONLY`]).
#[derive(Debug, Serialize)]
struct Restored {
    folder: String,
    outcome: &'static str,
    files: u64,
    bytes: u64,
    verified: u64,
    mismatched: Vec<String>,
    overlay: bool,
}

/// A restore's refusal of its folder, as its code (Appendix L).
fn folder_refused(why: &restore::Refusal, trace_id: &str) -> ErrorBody {
    match why {
        restore::Refusal::Synced(p) => {
            let mut e = ErrorBody::new(&codes::BACKUP_SYNCED_FOLDER, why.message(), trace_id);
            e.data = Some(json!({ "provider": p.name() }));
            e
        }
        restore::Refusal::NoRoom { .. } => {
            ErrorBody::new(&codes::STORE_DISK_FULL, why.message(), trace_id)
        }
        _ => invalid(why.message(), trace_id),
    }
}

/// A short or full backup id: lowercase hex.
fn is_backup_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The restore job's failure with `spec` and `message`.
fn final_error(spec: &CodeSpec, message: impl Into<String>, trace_id: &str) -> JobFailure {
    JobFailure::Final(ErrorBody::new(spec, message, trace_id))
}

impl Backups {
    fn restore_slot(&self) -> std::sync::MutexGuard<'_, Option<RestoreSlot>> {
        self.restoring
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Lets the restore slot of `token` go, and the lock with it; whether it was that slot.
    fn release_restore(&self, token: u64) -> bool {
        let mut slot = self.restore_slot();
        if slot.as_ref().is_some_and(|s| s.token == token) {
            *slot = None;
            true
        } else {
            false
        }
    }

    /// `backup.restore` (module docs, "Restore"): every check and refusal before restic
    /// restores anything, then the job.
    async fn restore_tool(
        &self,
        ctx: &CallCtx,
        args: RestoreArgs,
    ) -> Result<(RunSubmitted, String), ErrorBody> {
        let trace = ctx.trace_id.as_str();
        owner_only(&ctx.session.caller, trace)?;
        let what = restore::What::parse(
            &args.what.kind,
            args.what.r#ref.as_deref(),
            args.what.path.as_deref(),
        )
        .map_err(|m| invalid(m, trace))?;
        let Some(record) = self
            .records(trace)?
            .into_iter()
            .find(|r| r.id == args.destination)
        else {
            return Err(invalid(records::NO_SUCH_DRIVE, trace));
        };
        let to = PathBuf::from(&args.to);
        {
            let (env, to, synced) = (
                self.env.clone(),
                to.clone(),
                self.setup.facts.synced_by.clone(),
            );
            blocking(move || {
                restore::check_folder(&to, &restore::forbidden_folders(&env), &*synced)
            })
            .await
            .map_err(|why| folder_refused(&why, trace))?;
        }
        // One restore or run at a time: a run holds the lock through its retention, prune and
        // check, whose restic locks a restore would meet.
        if self.busy_now() {
            return Err(self.restore_busy(trace));
        }
        let guard = self
            .shared
            .lock
            .try_take_for_restore()
            .ok_or_else(|| self.restore_busy(trace))?;
        let volumes = self.volumes().await;
        let Found::Here(repo) = drive::find(&record.drive(), &volumes) else {
            return Err(ErrorBody::new(
                &codes::BACKUP_DESTINATION_MISSING,
                run::missing_message(&record.label),
                trace,
            ));
        };
        if !matches!(self.shared.secrets.get(&entry(&record.id)), Ok(Some(_))) {
            return Err(ErrorBody::new(
                &codes::BACKUP_WRONG_PASSWORD,
                run::wrong_password_message(&record.label),
                trace,
            ));
        }
        let wanted = args.backup_id.trim().to_ascii_lowercase();
        if !is_backup_id(&wanted) {
            return Err(invalid(restore::gone_message(&record.label), trace));
        }
        let operation = self.shared.operations.open(&record.id, None);
        let restic = self.restic(RepoAddr::Folder(repo), &record.id, &operation);
        let (label, trace_owned) = (record.label.clone(), trace.to_string());
        let what_read = what.clone();
        let read =
            blocking(move || read_backup(&restic, &wanted, &what_read, &label, &trace_owned)).await;
        drop(operation);
        let read = read?;
        {
            let (to, needed, free) = (to.clone(), read.needed, self.setup.facts.free_bytes.clone());
            blocking(move || restore::check_room(&to, needed, &*free))
                .await
                .map_err(|why| folder_refused(&why, trace))?;
        }
        let token = new_token();
        let what = read.what;
        let includes = restore::plan(&what, &read.map);
        {
            let mut slot = self.restore_slot();
            if slot.is_some() {
                return Err(self.restore_busy(trace));
            }
            *slot = Some(RestoreSlot {
                token,
                guard,
                prepared: Prepared {
                    destination: record.id.clone(),
                    label: record.label.clone(),
                    backup_id: read.backup_id,
                    backup_time: read.backup_time,
                    workspace_id: read.workspace_id,
                    map: read.map,
                    stage: read.stage,
                    what,
                    includes,
                    to,
                },
            });
        }
        let spec = JobSpec {
            kind: RESTORE_KIND,
            lane: Lane::Cpu,
            priority: Priority::for_caller(&ctx.session.caller, false),
            module: BACKUP_MODULE.to_string(),
            args: serde_json::to_value(RestoreJobArgs {
                destination: record.id,
                token,
            })
            .expect("the job's arguments serialise"),
            project: None,
            asset_id: None,
            doc_id: None,
            expected_secs: 0,
            expected_output_bytes: 0,
            vram_need_mib: None,
            engine: None,
            group: None,
            external_side_effects: false,
        };
        // The call's arguments hold the folder and the file's path: the job keeps no copy of
        // them (its `job.retry` re-runs nothing, and the diagnostics bundle names no path).
        let mut caller = ctx.job_caller();
        caller.origin = None;
        match ctx.jobs.submit(&caller, spec).await {
            Ok(job) => {
                let summary = format!("restore job {} is {}", job.job_id, job.status.wire());
                Ok((RunSubmitted { job }, summary))
            }
            Err(e) => {
                self.release_restore(token);
                Err(e)
            }
        }
    }

    /// The restore job's one attempt (module docs, "Restore").
    async fn restore_job(&self, job: &JobCtx) -> Result<JobDone, JobFailure> {
        let trace = job.trace_id.as_str();
        let args: RestoreJobArgs = serde_json::from_value(job.spec.args.clone()).map_err(|e| {
            final_error(
                &codes::CORE_BUG,
                format!("backup.restore's job arguments can't be read: {e}"),
                trace,
            )
        })?;
        // A restart never holds a restore's job (it is interrupted, Appendix L): this is the
        // fallback for one that runs without its slot all the same.
        let Some(slot) = self.restore_slot().take_if(|s| s.token == args.token) else {
            return Err(final_error(
                &codes::PARAMS_INVALID,
                restore::RESTARTED,
                trace,
            ));
        };
        let RestoreSlot {
            guard, prepared: p, ..
        } = slot;
        let ended = self.restoring_into(job, &p).await;
        drop(guard);
        ended
    }

    async fn restoring_into(&self, job: &JobCtx, p: &Prepared) -> Result<JobDone, JobFailure> {
        let trace = job.trace_id.as_str();
        // Checked again, as the call checked it: the folder may have changed since (become a
        // workspace, or synced).
        {
            let (env, to, synced) = (
                self.env.clone(),
                p.to.clone(),
                self.setup.facts.synced_by.clone(),
            );
            let still = blocking(move || {
                restore::check_folder(&to, &restore::forbidden_folders(&env), &*synced)
                    .and_then(|()| fsops::ensure_dir(&to).map_err(|_| restore::Refusal::NotEmpty))
            })
            .await;
            if let Err(why) = still {
                return Err(JobFailure::Final(folder_refused(&why, trace)));
            }
        }
        let Some(record) = self
            .records(trace)
            .map_err(JobFailure::Final)?
            .into_iter()
            .find(|r| r.id == p.destination)
        else {
            return Err(final_error(
                &codes::PARAMS_INVALID,
                "That backup drive isn't set up here any more.",
                trace,
            ));
        };
        let volumes = self.volumes().await;
        let Found::Here(repo) = drive::find(&record.drive(), &volumes) else {
            return Err(final_error(
                &codes::BACKUP_DESTINATION_MISSING,
                run::missing_message(&p.label),
                trace,
            ));
        };
        let operation = self.shared.operations.open(&record.id, None);
        let cancel = CancellationToken::new();
        let restic = self
            .restic(RepoAddr::Folder(repo), &record.id, &operation)
            .cancelled_by(cancel.clone());
        let mut watch = job.cancel.clone();

        // Restore: each include in turn.
        job.set_phase(PHASE_RESTORE);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<u64>();
        let calls: Vec<Vec<OsString>> = p
            .includes
            .iter()
            .map(|inc| restore_args(&p.backup_id, inc, &p.map, &p.to))
            .collect::<Option<_>>()
            .ok_or_else(|| final_error(&codes::BACKUP_TOOL, RESTORE_UNMAPPED, trace))?;
        let ran = {
            let restic = restic.clone();
            let cancel = cancel.clone();
            tokio::task::spawn_blocking(move || {
                let n = calls.len().max(1) as u64;
                for (i, call) in calls.iter().enumerate() {
                    if cancel.is_cancelled() {
                        return restic::Outcome::Cancelled;
                    }
                    let base = i as u64 * 100 / n;
                    let outcome = restic.run_unlocking(call, |m| {
                        if let Message::Status(s) = m {
                            let pct = (s.percent_done.clamp(0.0, 1.0) * 100.0).floor() as u64;
                            let _ = tx.send(base + pct / n);
                        }
                    });
                    if outcome != restic::Outcome::Ok {
                        return outcome;
                    }
                }
                restic::Outcome::Ok
            })
        };
        tokio::pin!(ran);
        let outcome = loop {
            tokio::select! {
                ended = &mut ran => break ended.unwrap_or_else(|e| {
                    tracing::error!(panicked = e.is_panic(), "a restore's restic call stopped unexpectedly");
                    restic::Outcome::Failed(restic::Failure::new(End::Unexpected, ""))
                }),
                Some(percent) = rx.recv() => job.progress(percent.min(100), 100, None),
                changed = watch.changed(), if !cancel.is_cancelled() => {
                    if changed.is_err() || *watch.borrow() {
                        cancel.cancel();
                    }
                }
            }
        };
        if outcome == restic::Outcome::Cancelled {
            return Err(JobFailure::Final(cancelled_error(trace)));
        }
        if let Some(e) = restic_error(outcome, &p.label, trace) {
            return Err(JobFailure::Final(e));
        }

        // Verify: the sealed files against their manifests.
        job.set_phase(PHASE_VERIFY);
        let mut found = {
            let (side, what, map) = (p.to.clone(), p.what.clone(), p.map.clone());
            let (stage, id) = (p.stage.clone(), p.backup_id.clone());
            let restic = restic.clone();
            blocking(move || {
                let mut manifest = |rel: &str| {
                    let rel_path = stage::relative(rel).ok()?;
                    for at in [
                        side.join(restore::SIDE_WORKSPACE).join(&rel_path),
                        restore::SIDE_STAGE
                            .split('/')
                            .fold(side.clone(), |a, n| a.join(n))
                            .join("workspace")
                            .join(&rel_path),
                    ] {
                        if let Ok(text) = std::fs::read_to_string(lil_platform::fs::long_path(&at))
                        {
                            return Some(text);
                        }
                    }
                    let (outcome, text) = restic.run_text_unlocking(&[
                        "dump".to_string(),
                        id.clone(),
                        format!("{stage}/workspace/{rel}"),
                    ]);
                    (outcome == restic::Outcome::Ok).then_some(text)
                };
                restore::verify(&side, &what, &map, &mut manifest)
            })
            .await
        };
        drop(operation);

        // Overlay: a whole workspace's staged items, and its restore.json.
        let whole = p.what.is_whole();
        if whole {
            job.set_phase(PHASE_OVERLAY);
            let (side, map) = (p.to.clone(), p.map.clone());
            let file = restore::RestoreFile {
                version: restore::RESTORE_VERSION,
                destination: p.destination.clone(),
                backup_id: p.backup_id.clone(),
                backup_time: p.backup_time.clone(),
                workspace_id: p.workspace_id.clone(),
                made: lil_schema::time::rfc3339(self.now()),
            };
            let not_overlaid = blocking(move || {
                let not_overlaid = restore::overlay(&side, &map)
                    .map_err(|e| (e.code(), restore::overlay_message(&e)))?;
                restore::write_restore_file(&side, &file).map_err(|e| {
                    (
                        codes::STORE_IO.code,
                        format!("restore.json can't be written: {}.", e.kind()),
                    )
                })?;
                Ok(not_overlaid)
            })
            .await
            .map_err(|(code, message)| final_error(spec_of(code), message, trace))?;
            found.mismatched.extend(not_overlaid);
            found.mismatched.sort();
            found.mismatched.dedup();
        }
        let (files, bytes) = {
            let side = p.to.clone();
            blocking(move || restore::count(&side)).await
        };
        tracing::info!(
            destination = %p.destination,
            files,
            bytes,
            verified = found.verified,
            mismatched = found.mismatched.len(),
            "backup.restore"
        );
        let result = Restored {
            folder: p.to.display().to_string(),
            outcome: if found.mismatched.is_empty() {
                "ok"
            } else {
                "partial"
            },
            files,
            bytes,
            verified: found.verified,
            mismatched: found.mismatched,
            overlay: whole,
        };
        Ok(JobDone {
            structured: serde_json::to_value(result).expect("the result serialises"),
            artifacts: Vec::new(),
            record: None,
            windows: Vec::new(),
        })
    }
}

/// The phases of a restore's job (Appendix L "Restore").
const PHASE_RESTORE: &str = "restore";
const PHASE_VERIFY: &str = "verify";
const PHASE_OVERLAY: &str = "overlay";

/// What [`read_backup`] learned of the backup.
struct ReadBackup {
    backup_id: String,
    backup_time: String,
    workspace_id: Option<String>,
    map: StageMap,
    stage: String,
    /// What it restores: the one asked for, a file named as the backup names it (case aside).
    what: restore::What,
    /// The bytes the restore writes, about.
    needed: u64,
}

/// Reads the backup `wanted` (a short or full id) through `restic`: its snapshot, its
/// `stage-map.json`, and whether it holds `what` and how large that is. Each refusal in
/// Appendix L's words.
fn read_backup(
    restic: &Restic,
    wanted: &str,
    what: &restore::What,
    label: &str,
    trace: &str,
) -> Result<ReadBackup, ErrorBody> {
    let mut found = Vec::new();
    let outcome = restic.run_unlocking(&["snapshots"], |m| {
        if let Message::Snapshots(s) = m {
            found = s;
        }
    });
    if let Some(e) = restic_error(outcome, label, trace) {
        return Err(e);
    }
    let mut matching = found.into_iter().filter(|s| s.id.starts_with(wanted));
    let snapshot = match (matching.next(), matching.next()) {
        (Some(snapshot), None) => snapshot,
        (Some(_), Some(_)) => return Err(invalid(restore::ambiguous_message(label), trace)),
        (None, _) => return Err(invalid(restore::gone_message(label), trace)),
    };
    let not_held = || invalid(restore::NOT_HELD, trace);
    let stage = restore::stage_in_backup(&snapshot.paths).ok_or_else(not_held)?;
    let (outcome, text) = restic.run_text_unlocking(&[
        "dump".to_string(),
        snapshot.id.clone(),
        format!("{stage}/{}", stage::MAP_FILE),
    ]);
    if let Some(e) = restic_error(outcome, label, trace) {
        return Err(e);
    }
    let map: StageMap = serde_json::from_str(&text).map_err(|_| not_held())?;
    // `ls --recursive` of `paths` in the backup: whether it holds any of them, and the bytes of
    // the files it lists; each node's path to `each` as well.
    let list = |paths: &[String], each: &mut dyn FnMut(&str)| {
        let mut args = vec![
            "ls".to_string(),
            "--recursive".to_string(),
            snapshot.id.clone(),
        ];
        args.extend(paths.iter().cloned());
        let (mut held, mut bytes) = (false, 0u64);
        let outcome = restic.run_unlocking(&args, |m| {
            if let Message::Node(node) = m {
                held |= paths.iter().any(|p| {
                    node.path.eq_ignore_ascii_case(p)
                        || node
                            .path
                            .get(..p.len())
                            .is_some_and(|head| head.eq_ignore_ascii_case(p))
                            && node.path.as_bytes().get(p.len()) == Some(&b'/')
                });
                if node.kind == "file" {
                    bytes += node.size;
                }
                each(&node.path);
            }
        });
        match restic_error(outcome, label, trace) {
            Some(e) => Err(e),
            None => Ok((held, bytes)),
        }
    };
    let mut what = what.clone();
    let needed = if what.is_whole() {
        // The workspace as the backup's summary sizes it, and the stage folder once more: the
        // restore writes the stage as it was, then the overlay a second copy of each item.
        let (_, staged) = list(std::slice::from_ref(&stage), &mut |_| {})?;
        snapshot
            .summary
            .as_ref()
            .map_or(0, |s| s.total_bytes_processed)
            .saturating_add(staged)
    } else {
        let paths = |what: &restore::What| -> Result<Vec<String>, ErrorBody> {
            restore::plan(what, &map)
                .iter()
                .map(|inc| restore::include_in_backup(inc, &map.roots))
                .collect::<Option<_>>()
                .ok_or_else(not_held)
        };
        let (mut held, mut bytes) = list(&paths(&what)?, &mut |_| {})?;
        // A file named in another case than the backup's (a Windows path's case doesn't
        // matter, restic's does): the workspace's listing names it as the backup does.
        if !held && let restore::What::File { path } = &what {
            let root =
                restore::token_in_backup(stage::WORKSPACE, &map.roots).ok_or_else(not_held)?;
            let wanted = format!("{root}/{path}");
            let mut named = None;
            list(std::slice::from_ref(&root), &mut |node| {
                if named.is_none() && node.eq_ignore_ascii_case(&wanted) {
                    named = node.get(root.len() + 1..).map(str::to_string);
                }
            })?;
            if let Some(path) = named {
                what = restore::What::File { path };
                (held, bytes) = list(&paths(&what)?, &mut |_| {})?;
            }
        }
        if !held {
            return Err(not_held());
        }
        bytes
    };
    let backup_time = snapshot
        .time_utc()
        .map_or_else(|| snapshot.time.clone(), lil_schema::time::rfc3339);
    Ok(ReadBackup {
        workspace_id: snapshot
            .tags
            .iter()
            .find_map(|t| t.strip_prefix("ws-"))
            .map(str::to_string),
        backup_id: snapshot.id,
        backup_time,
        map,
        stage,
        what,
        needed,
    })
}

/// `restic restore`'s arguments for `include` of the backup `id` restored into `side`;
/// `None` when its folder can't be named in the backup.
fn restore_args(
    id: &str,
    include: &restore::Include,
    map: &StageMap,
    side: &Path,
) -> Option<Vec<OsString>> {
    let from = restore::token_in_backup(&include.from, &map.roots)?;
    let target = include
        .into
        .split('/')
        .fold(side.to_path_buf(), |acc, n| acc.join(n));
    let mut args: Vec<OsString> = vec![
        "restore".into(),
        format!("{id}:{from}").into(),
        "--target".into(),
        target.into_os_string(),
        "--overwrite".into(),
        "never".into(),
    ];
    if let Some(name) = &include.only {
        args.push("--include".into());
        args.push(format!("/{name}").into());
    }
    Some(args)
}

/// The refusal for a drive that can't hold backups (Appendix L `backup.destination_add`).
fn refusal(why: &WhyNot, trace_id: &str) -> ErrorBody {
    match why {
        WhyNot::SameDisk => ErrorBody::new(
            &codes::BACKUP_SAME_DISK,
            "A backup can't live on the disk it protects",
            trace_id,
        ),
        WhyNot::Synced(p) => {
            let mut e = ErrorBody::new(
                &codes::BACKUP_SYNCED_FOLDER,
                format!(
                    "This folder is synced by {}: a backup can't live there",
                    p.name()
                ),
                trace_id,
            );
            e.data = Some(json!({ "provider": p.name() }));
            e
        }
        WhyNot::NoRoom => ErrorBody::new(
            &codes::STORE_DISK_FULL,
            "Not enough free space for a first backup",
            trace_id,
        ),
        WhyNot::NotFixedOrRemovable => invalid(
            "Backups need a drive in or plugged into this PC, not a network or disc drive",
            trace_id,
        ),
    }
}

/// `backup.destination_add`'s `backup.tool` when restic made the backups on `label` but didn't
/// say which (Appendix L "restic's exit codes").
fn no_repo_id(label: &str) -> String {
    format!("The backup tool didn't say which backups it set up on {label}, so it wasn't added.")
}

/// A restore's `backup.tool` when the backup names a folder this PC has no place for
/// (Appendix L "restic's exit codes").
const RESTORE_UNMAPPED: &str =
    "That backup holds a folder LILITH can't restore on this PC, so nothing was restored.";

/// The error a restic call's `outcome` is, if it is one (Appendix L "restic's exit codes").
fn restic_error(outcome: restic::Outcome, label: &str, trace_id: &str) -> Option<ErrorBody> {
    let (spec, message) = match outcome {
        restic::Outcome::Ok => return None,
        restic::Outcome::NoRepo => (
            &codes::BACKUP_DESTINATION_MISSING,
            run::missing_message(label),
        ),
        restic::Outcome::WrongPassword => (
            &codes::BACKUP_WRONG_PASSWORD,
            run::wrong_password_message(label),
        ),
        // A cancel nothing here asked for, exit code 3 where nothing is partial, or a lock
        // where nothing unlocks: each a failure (`restic::Failure::of`).
        other => {
            return restic::Failure::of(other).map(|f| run::tool_error(&f, label, trace_id));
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

/// The recovery sheet's text (Appendix L), made on `made`.
fn sheet_text(made: &str, grouped: &str) -> String {
    [
        "LILITH backup recovery sheet".to_string(),
        format!("Made {made}"),
        format!("Password: {grouped}"),
        "This password opens every backup LILITH made on this PC. Without it no backup can be \
         restored, and nobody can recover it for you, LILITH included."
            .to_string(),
        "Keep this sheet away from this PC: print it, or save it somewhere that is neither this \
         PC nor the backup drive."
            .to_string(),
        "To use your backups on another PC, or after reinstalling: install LILITH, connect the \
         backup drive, run lil backup reconnect and type this password."
            .to_string(),
    ]
    .join("\n")
}

/// What `backup.destination_add`'s idempotency row keeps: the answer with `recovery_sheet:
/// null`, so a retry with its key never gives the words again (Appendix L).
fn without_sheet(out: &ToolOutput) -> ToolOutput {
    let mut kept = out.clone();
    if let Some(map) = kept.structured.as_object_mut()
        && map.contains_key("recovery_sheet")
    {
        map.insert("recovery_sheet".to_string(), Value::Null);
    }
    kept
}

/// `backup.run`'s job, and its completion (module docs).
#[derive(Debug, Clone)]
pub struct RunJob(Arc<Backups>);

impl RunJob {
    pub fn new(backups: &Arc<Backups>) -> Arc<RunJob> {
        Arc::new(RunJob(backups.clone()))
    }
}

impl JobHandler for RunJob {
    fn kind(&self) -> &'static str {
        RUN_KIND
    }

    fn run<'a>(&'a self, job: &'a JobCtx) -> JobFuture<'a, Result<JobDone, JobFailure>> {
        Box::pin(self.0.run_job(job))
    }

    fn cancel_in_engine<'a>(&'a self, _job: &'a JobCtx) -> JobFuture<'a, ()> {
        Box::pin(std::future::ready(()))
    }
}

impl JobCompletion for RunJob {
    /// A `backup.run` job that ended without running (cancelled while it waited) lets its
    /// slot, and the lock, go. Its end change is queued with no run out, as `run_job`'s is
    /// ([`Backups::ended`]): a run that reserves the slot meanwhile is never its state.
    fn completed<'a>(
        &'a self,
        job: &'a JobCtx,
        _outcome: &'a Outcome<ToolOutput>,
        _done: Option<&'a JobDone>,
    ) -> JobFuture<'a, ()> {
        Box::pin(async move {
            if job.spec.kind != RUN_KIND {
                return;
            }
            let Ok(args) = serde_json::from_value::<JobArgs>(job.spec.args.clone()) else {
                return;
            };
            if self.0.release(args.token) {
                // A test may hold the completion here, after the release and before its end
                // change is queued.
                self.0.held_at("backup.run_never_ran").await;
                self.0
                    .ended(only(&args.destinations), Some(job.id.as_str()))
                    .await;
            }
        })
    }
}

/// `backup.restore`'s job, and its completion (module docs, "Restore").
#[derive(Debug, Clone)]
pub struct RestoreJob(Arc<Backups>);

impl RestoreJob {
    pub fn new(backups: &Arc<Backups>) -> Arc<RestoreJob> {
        Arc::new(RestoreJob(backups.clone()))
    }
}

impl JobHandler for RestoreJob {
    fn kind(&self) -> &'static str {
        RESTORE_KIND
    }

    fn run<'a>(&'a self, job: &'a JobCtx) -> JobFuture<'a, Result<JobDone, JobFailure>> {
        Box::pin(self.0.restore_job(job))
    }

    fn cancel_in_engine<'a>(&'a self, _job: &'a JobCtx) -> JobFuture<'a, ()> {
        Box::pin(std::future::ready(()))
    }
}

impl JobCompletion for RestoreJob {
    /// A `backup.restore` job that ended without running (cancelled while it waited) lets its
    /// slot, and the lock, go.
    fn completed<'a>(
        &'a self,
        job: &'a JobCtx,
        _outcome: &'a Outcome<ToolOutput>,
        _done: Option<&'a JobDone>,
    ) -> JobFuture<'a, ()> {
        Box::pin(async move {
            if job.spec.kind != RESTORE_KIND {
                return;
            }
            if let Ok(args) = serde_json::from_value::<RestoreJobArgs>(job.spec.args.clone()) {
                self.0.release_restore(args.token);
            }
        })
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The sheet's lines are Appendix L's, the password in groups of 4.
    #[test] // spec: OPS-050
    fn the_recovery_sheet_reads_as_the_appendix() {
        let grouped = Secret::new("A".repeat(52)).grouped();
        let text = sheet_text("19 December 2026", &grouped);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 6);
        assert_eq!(lines[0], "LILITH backup recovery sheet");
        assert_eq!(lines[1], "Made 19 December 2026");
        assert_eq!(lines[2], format!("Password: {}", ["AAAA"; 13].join(" ")));
        assert!(lines[3].starts_with("This password opens every backup LILITH made on this PC."));
        assert!(lines[5].ends_with("run lil backup reconnect and type this password."));
    }

    /// `{:?}` of the sheet, or of an answer holding it, never shows the password or the words.
    #[test] // spec: OPS-050
    fn debug_never_shows_the_sheet() {
        let grouped = Secret::new("B".repeat(52)).grouped().to_string();
        let added = AddResult {
            destination: RecordView {
                id: "dst_0123abcd".into(),
                kind: KIND_DRIVE.into(),
                label: "Blue".into(),
                created: "2026-12-19T10:00:00Z".into(),
                repo_id: "5f1e".into(),
                volume_guid: "{g}".into(),
                marker: "dst_0123abcd".into(),
                path: records::repository_path("5f1e"),
                checking: false,
            },
            recovery_sheet: Some(RecoverySheet {
                text: sheet_text("19 December 2026", &grouped),
                password: grouped.clone(),
            }),
        };
        let shown = format!("{added:?}");
        assert!(shown.contains("dst_0123abcd"), "{shown}");
        assert!(!shown.contains("BBBB"), "{shown}");
        assert!(!shown.contains("recovery sheet"), "{shown}");
    }

    /// The stored outcome keeps everything but the sheet, which is `null`.
    #[test] // spec: OPS-050
    fn the_stored_outcome_has_no_sheet() {
        let out = ToolOutput {
            structured: json!({"destination": {"id": "dst_0123abcd"}, "recovery_sheet": {"password": "x", "text": "y"}}),
            artifacts: Vec::new(),
            summary_text: "Added".into(),
        };
        let kept = without_sheet(&out);
        assert_eq!(
            kept.structured,
            json!({"destination": {"id": "dst_0123abcd"}, "recovery_sheet": null})
        );
        assert_eq!(kept.summary_text, "Added");
    }
}
