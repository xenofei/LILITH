//! `backup.destination_add`: its checks and facts, the add itself, the end of its call, and what
//! takes back an add that failed (its repository's folders, and those an earlier add left on the
//! drive). Whether an add that made the password stands is decided in `sheet.rs`.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use lil_platform::volume::Volume;
use lil_protocol::app::{BackupAddFacts, ConfirmFacts, SheetTo};
use lil_protocol::{CallerKind, ErrorBody, Outcome, ToolOutput, codes};
use serde_json::{Value, json};

use super::left::Left;
use super::sheet::{AddUndo, Decided, OpenAdd, OpenAddGuard, SheetAck, UnsavedAdd, sheet_text};
use super::{
    ADD_UNDOING, AddArgs, AddResult, Backups, CallKey, DRIVE_TAKEN, Folders, MARKER_TEMP,
    MARKS_UNREAD, REMNANTS, RecordView, RecoverySheet, add_call, blocking, invalid, io_error,
    no_repo_id, panel_only, restic_error, state_error, volume_here,
};
use crate::backup::drive::{self, BACKUPS_FOLDER, MARKER_FILE, Marker, WhyNot};
use crate::backup::records::{self, DEFAULT_LABEL, KIND_DRIVE, Record};
use crate::backup::restic::{Message, RepoAddr};
use crate::backup::secret::{self, Secret, entry};
use crate::backup::{adding, run};
use crate::events::{Op, spawn_watched};
use crate::state::WorkspaceRef;
use crate::store::fsops;
use crate::tools::registry::{CallCtx, FinishedCall};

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

/// What `backup.destination_add` checked before anything is written.
struct AddPlan {
    volume: Volume,
    label: String,
    /// The destination whose password the new one gets; `None`: the call makes the password.
    first: Option<Record>,
}

impl Backups {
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

    pub(super) async fn add_facts(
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

    pub(super) async fn add(
        &self,
        ctx: &CallCtx,
        args: AddArgs,
    ) -> Result<(AddResult, String), ErrorBody> {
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
                self.listing_settled(&id);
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
    pub(super) async fn finish_add(&self, call: FinishedCall) -> Option<Outcome<ToolOutput>> {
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
            let rt = tokio::runtime::Handle::current();
            let sink = self.events.diagnostics_sink();
            spawn_watched(&rt, sink, "backup.settle_add", async move {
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
    pub(super) async fn marked_ids(&self, trace_id: &str) -> Result<Vec<String>, ErrorBody> {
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
    pub(super) async fn undo(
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
            self.new_folder_gone(id);
            Folders::Gone
        } else {
            tracing::warn!(
                destination = id,
                "a failed backup drive add couldn't remove its new folder"
            );
            let diagnostics = self.diagnostics();
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                Op::new("backup.remove_new_folder", id),
                "The new folder of a backup drive that couldn't be added is still on the drive.",
                json!({"destination": id}),
            );
            Folders::Stay
        }
    }

    /// The folders the add of `id` made are gone from its drive (QA-114).
    pub(super) fn new_folder_gone(&self, id: &str) {
        self.diagnostics().settled(
            &codes::CORE_UPKEEP_FAILED,
            Op::new("backup.remove_new_folder", id),
        );
    }

    /// Leaves the new drive `id`, its mark kept, to the left drives' retry as `remnant`
    /// ([`Left::Remnants`] or [`Left::RemnantsAway`]): it finishes the undo's folders, and its
    /// entry, as a start's undo with no record ([`Backups::undo_left`]).
    pub(super) fn set_remnant(&self, id: &str, remnant: Left) {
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

/// What `backup.destination_add`'s idempotency row keeps: the answer with `recovery_sheet:
/// null`, so a retry with its key never gives the words again (Appendix L).
pub(super) fn without_sheet(out: &ToolOutput) -> ToolOutput {
    let mut kept = out.clone();
    if let Some(map) = kept.structured.as_object_mut()
        && map.contains_key("recovery_sheet")
    {
        map.insert("recovery_sheet".to_string(), Value::Null);
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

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
