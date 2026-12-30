//! The recovery sheet of an add that made the password, and what decides whether that add stands:
//! the add while it is open, its sheet's acknowledgement, its mark, and its undo (the parent's
//! module docs, "Secrets"; Appendix L "The recovery sheet").

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use lil_protocol::backup::{AddState, AddStateReason, BackupAddStateResult};
use lil_protocol::{ErrorBody, codes};
use serde_json::json;

use super::left::Left;
use super::{
    ADD_UNDOING, Backups, CallKey, Folders, SHEET_NOT_YOURS, SHEET_UNKNOWN, blocking, drive_here,
};
use crate::backup::records::{self, Record};
use crate::backup::secret::entry;
use crate::events::{Op, spawn_watched};
use crate::tools::dispatcher::KeyRelease;
use crate::tools::registry::CallEnd;

/// An add that made the password, from its body until it stands or is undone: in its call's
/// hold ([`CallHold`](crate::tools::CallHold)), then [`Backups::finish_add`]'s. Dropped armed
/// (the call ended before its hook, or the hook itself stopped: a panic, a dropped future), it
/// releases the add's key (or, for a call that ended before its hook, finds the dispatcher's
/// release; or keeps what [`UnsavedAdd::release_key`] found) and undoes the add, which takes
/// `changing` again for its undo ([`Backups::undo_add`]) and lets it go only once that is done. Dropped once the app that asked acknowledged its sheet
/// ([`UnsavedAdd::stand`], or [`SheetAck::shown`]), it lists the drive instead: the sheet was
/// seen.
/// Disarmed ([`UnsavedAdd::disarm`]) once the add is listed or its undo has run.
pub(super) struct UnsavedAdd {
    pub(super) backups: Arc<Backups>,
    pub(super) undo: Option<AddUndo>,
    /// The app that asked acknowledged the sheet: the add stands, whatever stops it now.
    pub(super) stands: bool,
    /// What [`UnsavedAdd::release_key`] found, once it ran.
    pub(super) released: Option<bool>,
    /// The call's row, once the hook has it ([`FinishedCall::release`]).
    pub(super) release: Option<KeyRelease>,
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
pub(super) struct AddUndo {
    pub(super) id: String,
    pub(super) label: String,
    /// Its drive's volume GUID: its folders are found again by it ([`Backups::undo`]), never
    /// by the mount path the add saw.
    pub(super) volume_guid: String,
    pub(super) repo_id: String,
    /// `LILITH-Backups` was there before the add.
    pub(super) existed: bool,
    /// Its entry in [`Backups::open_adds`], till the add stands or its undo is done.
    pub(super) open: OpenAddGuard,
    /// `changing`, from when its undo takes it again till the undo is done; none before.
    pub(super) changing: Mutex<Option<tokio::sync::OwnedMutexGuard<()>>>,
}

/// An add that made the password whose answer isn't settled yet, in [`Backups::open_adds`]:
/// its destination id and label, its call and the session that made it, its drive, whether its
/// call ended before its hook, whether its undo has begun, and whether its sheet was
/// acknowledged.
pub(super) struct OpenAdd {
    pub(super) id: String,
    pub(super) label: String,
    pub(super) call: CallKey,
    pub(super) session: String,
    pub(super) volume_guid: String,
    pub(super) ended: CallEnd,
    pub(super) undoing: Arc<AtomicBool>,
    pub(super) ack: Arc<SheetAck>,
}

/// An add that made the password whose entry left [`Backups::open_adds`]: the session that made
/// it, its label, and whether it stood (its sheet acknowledged) or was undone. A late
/// `backup/sheet_shown` is answered from it ([`Backups::sheet_shown`]).
pub(super) struct SettledSheet {
    session: String,
    label: String,
    pub(super) stood: bool,
}

/// Whether the app that asked for an add that made the password said its recovery sheet is on
/// screen (`backup/sheet_shown`). One lock decides, so the acknowledgement and the end of the
/// add's wait for it never both win: once shown the add stands, once missed it is undone and a
/// late acknowledgement is refused.
#[derive(Default)]
pub(super) struct SheetAck {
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
pub(super) enum Ack {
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
pub(super) enum Decided {
    /// Its mark is cleared: it is listed.
    Stands,
    /// Its mark is on disk: it is undone.
    Undo,
    /// Its mark couldn't be read: nothing is removed, and it is left to the retry.
    Unknown,
}

impl SheetAck {
    pub(super) fn state(&self) -> std::sync::MutexGuard<'_, Ack> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The sheet was acknowledged: the add stands.
    fn shown(&self) -> bool {
        *self.state() == Ack::Shown
    }

    /// Waits for the acknowledgement, `within` at most, and no longer once `closed` is
    /// cancelled (the connection of the app that asked ended). What came of it is then decided
    /// under `weighing` ([`Backups::decide_open`]), which waits for one still clearing.
    pub(super) async fn wait_within(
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
    pub(super) fn undoing(&self) -> bool {
        self.undoing.load(Ordering::SeqCst) || self.ended.unsettled()
    }
}

/// Takes an add's entry out of [`Backups::open_adds`] when it is dropped: the add stands, or
/// its undo is done (its key released first, or kept refused, [`Backups::undo_add`]). What
/// became of it stays for a late `backup/sheet_shown` ([`SettledSheet`]).
pub(super) struct OpenAddGuard {
    pub(super) backups: Weak<Backups>,
    pub(super) id: String,
    pub(super) call: CallKey,
    pub(super) ended: CallEnd,
    pub(super) undoing: Arc<AtomicBool>,
    pub(super) ack: Arc<SheetAck>,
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
    pub(super) fn undo(&self) -> Option<&AddUndo> {
        self.undo.as_ref()
    }

    /// Releases the add's key, through the call's row the hook was given. Whether the key is
    /// free; kept, so a drop after it doesn't release (or count as released) again.
    pub(super) async fn release_key(&mut self) -> bool {
        let released = match self.release.take() {
            Some(release) => release.release().await,
            None => self.released.unwrap_or(true),
        };
        self.released = Some(released);
        released
    }

    /// The app that asked acknowledged the add's sheet: from now on it stands.
    pub(super) fn stand(&mut self) {
        self.stands = true;
    }

    /// The add stands, or its undo has run: nothing is undone on drop, and its entry and lock
    /// go now.
    pub(super) fn disarm(mut self) {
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
                let sink = backups.events.diagnostics_sink();
                spawn_watched(&rt, sink, "backup.end_dropped_add", async move {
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

impl Backups {
    /// Lists the new drive `id` whose sheet the app that asked acknowledged: listed first, so
    /// that app finds it at once; then its mark goes and the change is sent.
    pub(super) async fn list_standing(&self, id: &str) {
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
    pub(super) async fn decide_open(&self, undo: &AddUndo) -> Decided {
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
    pub(super) fn leave_unknown(&self, undo: &AddUndo) {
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
    pub(super) async fn undo_add(&self, undo: &AddUndo, released: bool) -> bool {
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
    pub(super) fn mark_flagged(&self, id: &str) {
        self.diagnostics()
            .settled(&codes::CORE_UPKEEP_FAILED, Op::new("backup.flag_mark", id));
    }

    /// Nothing is left to undo of the add of `id`: what stopped its undo before is over, its
    /// record that couldn't be taken out of the list too (QA-114).
    pub(super) fn add_undone(&self, id: &str) {
        self.diagnostics()
            .settled(&codes::CORE_UPKEEP_FAILED, Op::new("backup.undo_add", id));
        self.listing_settled(id);
    }

    /// The drive `id` is out of the list, or rightly in it: that it couldn't be taken out before
    /// is over (QA-114).
    pub(super) fn listing_settled(&self, id: &str) {
        self.diagnostics().settled(
            &codes::CORE_UPKEEP_FAILED,
            Op::new("backup.forget_destination", id),
        );
    }

    /// Removes the password's entry of the removed drive `id`; one that can't be removed is
    /// left to [`Backups::retry_passwords`].
    pub(super) fn remove_password(&self, id: &str) {
        let diagnostics = self.diagnostics();
        let op = Op::new("backup.remove_password", id);
        let removed = self.shared.secrets.remove(&entry(id));
        {
            let mut left = self
                .passwords_left
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            left.retain(|l| l != id);
            if removed.is_err() {
                left.push(id.to_string());
            }
        }
        if let Err(e) = removed {
            tracing::warn!(destination = %id, error = %e.0, "a removed backup destination's password entry couldn't be removed; the left drives' retry removes it");
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                op,
                "The password of a backup drive you removed is still in Windows' Credential Manager, because it couldn't be removed.",
                json!({"destination": id}),
            );
        } else {
            diagnostics.settled(&codes::CORE_UPKEEP_FAILED, op);
        }
    }

    /// Tries the entries [`Backups::remove_password`] left again. One whose drive `suite.toml`
    /// lists (put back there by hand, valid or not) is rightly there, so it is left no more, and
    /// what was reported of it is over; none goes while that can't be read.
    pub(super) fn retry_passwords(&self, left: Vec<String>) {
        let Ok((records, damaged)) = records::read_all(&self.env) else {
            return;
        };
        for id in left {
            if !damaged.contains(&id) && !records.iter().any(|r| r.id == id) {
                self.remove_password(&id);
                continue;
            }
            self.passwords_left
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|l| *l != id);
            self.diagnostics().settled(
                &codes::CORE_UPKEEP_FAILED,
                Op::new("backup.remove_password", &id),
            );
        }
    }

    /// Forgets the mark of the new drive `id` ([`records::clear_unseen`]): its sheet was
    /// acknowledged by the app that asked, or its add is undone. A mark that stays is undone at the next start.
    /// It is listed again ([`Backups::records`]).
    pub(super) async fn forget_unseen(&self, id: &str) {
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
    pub(super) async fn record_key_released(&self, id: &str) {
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
}

/// The recovery sheet's text (Appendix L), made on `made`.
pub(super) fn sheet_text(made: &str, grouped: &str) -> String {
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
        "Without LILITH: these are restic backups (restic.net, free). Type the password in \
         capitals without spaces."
            .to_string(),
        "README.txt in LILITH-Backups on the drive explains the rest.".to_string(),
    ]
    .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::records::KIND_DRIVE;
    use crate::backup::secret::Secret;
    use crate::tools::backup_tools::{AddResult, RecordView, RecoverySheet};

    /// The sheet's lines are Appendix L's, the password in groups of 4.
    #[test] // spec: OPS-050
    fn the_recovery_sheet_reads_as_the_appendix() {
        let grouped = Secret::new("A".repeat(52)).grouped();
        let text = sheet_text("19 December 2026", &grouped);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 8);
        assert_eq!(lines[0], "LILITH backup recovery sheet");
        assert_eq!(lines[1], "Made 19 December 2026");
        assert_eq!(lines[2], format!("Password: {}", ["AAAA"; 13].join(" ")));
        assert!(lines[3].starts_with("This password opens every backup LILITH made on this PC."));
        assert!(lines[5].ends_with("run lil backup reconnect and type this password."));
        assert_eq!(
            lines[6],
            "Without LILITH: these are restic backups (restic.net, free). Type the password in \
             capitals without spaces."
        );
        assert_eq!(
            lines[7],
            "README.txt in LILITH-Backups on the drive explains the rest."
        );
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
}
