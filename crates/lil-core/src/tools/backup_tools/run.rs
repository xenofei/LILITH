//! `backup.run` and its job: the lock in its slot, each destination in turn, and the changes a run
//! tells (the parent's module docs, "The run's lock"; "module docs" below are the parent's).

use std::sync::Arc;

use lil_protocol::{ErrorBody, Outcome, ToolOutput, codes};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{
    BACKUP_MODULE, Backups, NO_DESTINATION, RunArgs, RunRow, RunSlot, RunSubmitted, blocking,
    invalid, new_token, only, owner_only, spec_of,
};
use crate::backup::drive::{self, Found};
use crate::backup::records::Record;
use crate::backup::run::{self, Cancelled, Phase, RunCtx, RunResult, TAG_MANUAL};
use crate::backup::status::Running;
use crate::backup::{BackupGuard, records};
use crate::jobs::{
    JobCompletion, JobCtx, JobDone, JobFailure, JobFuture, JobHandler, JobSpec, Lane, Priority,
    cancelled_error,
};
use crate::state::WorkspaceRef;
use crate::tools::registry::CallCtx;

/// The kind of `backup.run`'s job.
pub const RUN_KIND: &str = "backup.run";

/// The job's arguments: no path, no secret.
#[derive(Debug, Serialize, Deserialize)]
struct JobArgs {
    destinations: Vec<String>,
    tag: String,
    /// The run slot's token (module docs).
    token: u64,
}

impl Backups {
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

    /// The destinations a run with none named backs up to (Appendix L `backup.run`): `records`
    /// without those merely away ([`drive::away`]), as long as another's drive is here. With none
    /// here it is all of them, so the run fails and says why. A drive at fault stays, and its part
    /// fails.
    async fn to_back_up(&self, records: Vec<Record>) -> Vec<String> {
        let volumes = self.volumes().await;
        let (one_is_here, found) = blocking(move || {
            let mut one_is_here = false;
            let mut found = Vec::with_capacity(records.len());
            for r in records {
                let at = drive::find(&r.drive(), &volumes);
                one_is_here |= matches!(at, Found::Here(_));
                found.push((drive::away(&r.drive(), &at, &volumes), r.id));
            }
            (one_is_here, found)
        })
        .await;
        let (left_out, wanted): (Vec<_>, Vec<_>) = found
            .into_iter()
            .partition(|(away, _)| one_is_here && *away);
        for (_, id) in left_out {
            tracing::info!(destination = %id, "a backup drive isn't connected, so the run leaves it out");
        }
        wanted.into_iter().map(|(_, id)| id).collect()
    }

    pub(super) async fn run_tool(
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
            None => self.to_back_up(records).await,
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
            stopped: None,
            folders: Vec::new(),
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
