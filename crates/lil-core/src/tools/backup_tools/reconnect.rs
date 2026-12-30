//! `lil backup reconnect`: `backup/reconnectable` and `backup/reconnect`.

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use lil_platform::volume::Volume;
use lil_protocol::backup::{BackupReconnectResult, BackupReconnectableResult, ReconnectableDrive};
use lil_protocol::{ErrorBody, codes};
use serde_json::json;

use super::{
    Backups, DRIVE_TAKEN, MARKS_UNREAD, RECONNECT_NOT_A_SHEET_PASSWORD, RECONNECT_NOTHING_FOUND,
    RECONNECT_PASSWORD_DIFFERS, RECONNECT_WRONG_PASSWORD, blocking, invalid, named_by,
    restic_error, volume_label,
};
use crate::backup::drive::{self, BACKUPS_FOLDER, Marker};
use crate::backup::records::{self, Record};
use crate::backup::restic::{self, End, RepoAddr};
use crate::backup::run;
use crate::backup::secret::{self, entry};
use crate::events::Op;

impl Backups {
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
        self.listing_settled(&id);
        tracing::info!(destination = %id, added, "a backup drive was reconnected");
        self.changed(Some(&id), None, None).await;
        Ok(BackupReconnectResult {
            destination: id,
            label,
            added,
        })
    }
}
