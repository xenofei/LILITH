//! The new drives a stopped core left marked as unseen: hidden at the start, then undone or kept,
//! with their retries, and the idempotency keys of their adds (Appendix L "The recovery sheet").

use std::path::Path;
use std::sync::PoisonError;
use std::sync::atomic::Ordering;

use lil_platform::volume::Volume;
use lil_protocol::{ErrorBody, ToolOutput, codes};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::sheet::OpenAdd;
use super::{
    ADD_SETTLING, ADD_UNDOING, Backups, KEYS_UNKNOWN, NOTHING_ADDED, SnapshotFiles, blocking,
    drive_here, snapshot_files, still_checking_message, volume_here,
};
use crate::backup::adding;
use crate::backup::drive::{self, BACKUPS_FOLDER};
use crate::backup::records::{self, DEFAULT_LABEL, Record};
use crate::backup::restic::{self, Message, RepoAddr};
use crate::backup::secret::entry;
use crate::events::Op;
use crate::state::StateDb;
use crate::store::Access;
use crate::workspace::WorkspaceHub;

/// Where this start's pass is with a new drive a stopped core left marked
/// ([`Backups::undo_unseen`]), then its retries ([`Backups::retry_left`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Left {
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
pub(super) type HeldKey = (String, String, String, Option<String>);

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

impl Backups {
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
    pub(super) fn refuse_replay(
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
    /// [`Backups::undo_add`]) is retried too, within [`Setup::left_retry`] after it was left, as
    /// is the password a removed drive left ([`Backups::retry_passwords`]);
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
            let passwords = self
                .passwords_left
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            if self.left().is_empty() && passwords.is_empty() {
                since = now;
                continue;
            }
            let due = now.saturating_sub(since) >= self.setup.left_retry;
            if due {
                since = now;
                self.retry_passwords(passwords);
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
        self.diagnostics()
            .passed(&codes::CORE_UPKEEP_FAILED, Op::of("backup.read_marks"));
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
    pub(super) async fn undo_left(
        &self,
        mark: &records::Unseen,
        volumes: &[Volume],
    ) -> Result<bool, Left> {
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
        self.new_folder_gone(id);
        Ok(true)
    }

    /// A new drive a stopped core left marked, decided ([`Backups::undo_left`]): kept, its mark
    /// goes, a key still pending with it (the add stood, so its stored `ok` is its answer);
    /// undone, its mark goes once its add's key is released, else it stays, flagged as done
    /// with, for the workspace's open that releases the key ([`records::drive_undone`]). Either
    /// way it is unhidden and announced. A live undo's settled sheet ([`Backups::add_state`])
    /// says it stood once it is kept.
    pub(super) async fn decided(&self, id: &str, undone: bool) {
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
    pub(super) fn unhide(&self, id: &str) {
        self.unseen_hidden
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|h| h != id);
        self.unseen_left
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(h, _)| h != id);
    }

    /// The refusal ([`still_checking_message`], `backup.destination_missing`) for a new drive a
    /// stopped core left marked that this start hasn't undone or kept yet: `id`, or else the
    /// first; `None` when there is none. It names the drive by its record's label; one whose
    /// record is gone is skipped, and while the list can't be read the words name no drive
    /// ([`LEFT_UNREADABLE`]). One found away whose drive was connected at the retries' last look
    /// ([`Backups::away_here`], at most [`Setup::away_poll`] ago) is said to be checked, as it
    /// is at that retry, never to be connected. Nothing here reads the volumes.
    pub(super) fn still_checking(
        &self,
        id: Option<&str>,
        adding: bool,
        trace_id: &str,
    ) -> Option<ErrorBody> {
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
}
