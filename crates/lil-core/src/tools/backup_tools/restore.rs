//! `backup.restore` and its job (the parent's module docs, "Restore"; "module docs" below are the
//! parent's).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError};

use lil_protocol::codes::{self, CodeSpec};
use lil_protocol::{ErrorBody, Outcome, ToolOutput};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{
    BACKUP_MODULE, Backups, RESTORE_KIND, RunSubmitted, blocking, invalid, new_token, owner_only,
    restic_error, spec_of,
};
use crate::backup::drive::{self, Found};
use crate::backup::restic::{self, End, Message, RepoAddr, Restic};
use crate::backup::secret::entry;
use crate::backup::stage::{self, StageMap};
use crate::backup::{BackupGuard, records, restore, run};
use crate::jobs::{
    JobCompletion, JobCtx, JobDone, JobFailure, JobFuture, JobHandler, JobSpec, Lane, Priority,
    cancelled_error,
};
use crate::store::fsops;
use crate::tools::registry::CallCtx;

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
pub(super) struct RestoreSlot {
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
pub(super) struct RestoreArgs {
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
    pub(super) async fn restore_tool(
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

/// A restore's `backup.tool` when the backup names a folder this PC has no place for
/// (Appendix L "restic's exit codes").
const RESTORE_UNMAPPED: &str =
    "That backup holds a folder LILITH can't restore on this PC, so nothing was restored.";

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
