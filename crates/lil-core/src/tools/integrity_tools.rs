//! The integrity pass's tools and its idle-time steps (OPS-109; Appendix L "The integrity
//! pass"). The pass itself, its cycles and findings, is [`crate::backup::integrity`].
//!
//! | Tool | Effect | Arguments | Answer |
//! |---|---|---|---|
//! | `integrity.status` | read | `{}` | the session workspace's cycle (the suite's with no workspace) and the findings of it and of the suite's database ([`Status`]) |
//! | `integrity.run` | write, a job | `{full?}` | `{job}`; the job's result `{checked_files, checked_bytes, found, skipped, skipped_manifests, cycle_done, line?}` |
//!
//! Both declare the module `backup` and are for every caller; a finding's `path` goes only to
//! `ui:*` and `cli` callers (Appendix L "Paths"). `integrity.status` reads only what the pass
//! stored, and `integrity.run` answers once its job is submitted: neither ever walks a folder or
//! hashes a file in the call.
//!
//! **Idle-time steps** ([`Integrity::spawn_idle`]). Every [`Timing::poll`] the core looks whether
//! it has been idle for the pass for [`Timing::idle_after`] ([`Activity`]: no job, backup,
//! restore or reconnect, and no counted call, a counted call being any but a `read` from a
//! `ui:*` session, with no call in flight). Then one step runs, of the first open workspace or
//! the suite's database whose cycle is under way or due ([`Start::IfDue`]), and it stops as soon
//! as a call starts, a job or a backup runs, or the core drains. The steps are no activity for
//! the core's idle exit (ARCH-020): they are neither calls nor jobs.
//!
//! **`integrity.run`'s job** runs the session workspace's cycle, then the suite's, step after
//! step, from the cursor (a cycle under way goes on, else one starts) or from the start with
//! `full: true`. It never waits for the backup lock: a backup, a restore or a reconnect takes the
//! lock and then queues its job on the same cpu lane, so a job that waited would keep the lane
//! from it for good. When the lock is held as a step begins, or a step stops for it, the job
//! saves its place and ends with `cycle_done: false` and the line [`STOPPED_FOR_BACKUP`]; the
//! idle pass carries the cycle on. While the workspace's index is on its first run
//! ([`crate::index::Index::finished_manifests`]), as it is after every start, the job waits for it,
//! giving way to the lock all the same; when that run failed, the job ends with
//! `state.unavailable`. The idle steps pass the workspace over in both cases. One check runs at a
//! time: a run that comes while another check runs answers at once all the same, and its job's phase reads
//! [`WAITING`] until it starts ([`CHECKING`] then); an idle-time step yields to it.
//!
//! **Events.** Each new finding raises one `integrity_mismatch` `{kind, code:
//! "integrity.mismatch", mismatch, at}` on `backups`, with no path. Nothing is ever repaired.
//!
//! **Diagnostics** hears of every mismatch in every cycle, a known one too, so a finding you
//! dismissed comes back while its file is still wrong: one `integrity.mismatch` finding at each
//! workspace, and one at the core's process for the suite's database ([`place_of`]). A cycle
//! that ends with nothing left that doesn't match verifies it.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use lil_platform::Clock;
use lil_platform::fs::Probe;
use lil_protocol::codes;
use lil_protocol::{CallerKind, EffectClass, ErrorBody};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;

use super::backup_tools::{BACKUP_MODULE, TOPIC, is_owner, state_error};
use super::dispatcher::CallObserver;
use super::registry::{Registry, typed_tool};
use crate::backup::BackupLock;
use crate::backup::integrity::{
    Activity, Database, Files, Kind, Mismatch, Pass, Report, SUITE_DB_PATH, SUITE_SCOPE, Start,
    Status, Stop, Target, Timing, WORKSPACE_DB_PATH,
};
use crate::events::{CORE_PROCESS, EventBus, Op, PlaceComponent, PlacedSink, spawn_watched};
use crate::index::IndexError;
use crate::jobs::{
    JobCtx, JobDone, JobFailure, JobFuture, JobHandler, JobSpec, JobSummary, Jobs, Lane, Priority,
    cancelled_error,
};
use crate::state::StateRegistry;
use crate::store::FailPoints;
use crate::workspace::{OpenWorkspace, WorkspaceHub};

/// The kind of `integrity.run`'s job.
pub const RUN_KIND: &str = "integrity.run";

/// Clears [`Integrity::checking`] when a job's check ends, however it ends.
struct Checking<'a>(&'a AtomicBool);

impl Drop for Checking<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// The phase of an `integrity.run` job while another check runs (Appendix L).
pub const WAITING: &str = "A check is already running; this one will start after it.";

/// The result line of a job that gave way to the backup lock (Appendix L).
pub const STOPPED_FOR_BACKUP: &str = concat!(
    "Stopped while LILITH works on its backups; ",
    "the check carries on by itself when LILITH is idle."
);

/// Its phase while it checks (Appendix L).
pub const CHECKING: &str = "Checking sealed files and databases";

/// `integrity.mismatch`'s message, which each `integrity_mismatch` event carries (Appendix L).
pub const MISMATCH_MESSAGE: &str =
    "A sealed file or a database no longer matches its record. Restore it from a backup.";

/// The `integrity_mismatch` event on `backups` for one new finding of the kind `mismatch`
/// (`missing`, `changed`, `damaged` or `database`), found at `at` (RFC 3339): no path, and
/// [`MISMATCH_MESSAGE`] as its owner text (Appendix L "The `backups` topic").
pub fn mismatch_event(mismatch: &str, at: &str) -> serde_json::Value {
    json!({
        "kind": "integrity_mismatch",
        "code": codes::INTEGRITY_MISMATCH.code,
        "message": MISMATCH_MESSAGE,
        "mismatch": mismatch,
        "at": at,
    })
}

/// Where Diagnostics keeps what doesn't match in `scope`: at the workspace, or at the core's
/// process for the suite's database.
fn place_of(scope: &str) -> (PlaceComponent, &str) {
    if scope == SUITE_SCOPE {
        (PlaceComponent::Process, CORE_PROCESS)
    } else {
        (PlaceComponent::Workspace, scope)
    }
}

/// What Diagnostics keeps of a mismatch: its kind and, for a sealed file, its project and asset
/// (the names under the keys a bundle numbers). Never its path or ref.
fn mismatch_data(mismatch: &Mismatch) -> Value {
    let mut data = json!({"kind": mismatch.kind});
    let parts: Vec<&str> = mismatch.path.split('/').collect();
    if let ["projects", project, "assets", asset, _, ..] = parts[..] {
        data["project"] = json!(project);
        data["asset_id"] = json!(asset);
    }
    data
}

/// The parts [`Integrity::new`] takes.
pub struct IntegrityParts {
    pub hub: Arc<WorkspaceHub>,
    pub states: Arc<StateRegistry>,
    pub probe: Arc<dyn Probe>,
    pub fp: Arc<FailPoints>,
    pub clock: Arc<dyn Clock>,
    pub events: Arc<EventBus>,
    pub lock: Arc<BackupLock>,
    pub timing: Timing,
}

/// The integrity pass's services: its steps, its idle time and its tools (module docs).
pub struct Integrity {
    /// The scopes whose last idle step couldn't run: a step looks every few seconds, so only
    /// the first failure after a success is reported ([`Integrity::first_failure`]).
    failing: Mutex<HashSet<String>>,
    pass: Pass,
    hub: Arc<WorkspaceHub>,
    states: Arc<StateRegistry>,
    clock: Arc<dyn Clock>,
    events: Arc<EventBus>,
    lock: Arc<BackupLock>,
    timing: Timing,
    fp: Arc<FailPoints>,
    activity: Arc<Activity>,
    /// Held by the step that runs: one at a time.
    stepping: tokio::sync::Mutex<()>,
    /// An `integrity.run` job is checking.
    checking: AtomicBool,
    /// The core's jobs, once they exist: a job running holds the idle steps off.
    jobs: Arc<OnceLock<Weak<Jobs>>>,
}

impl std::fmt::Debug for Integrity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Integrity").finish_non_exhaustive()
    }
}

/// The dispatcher tells the idle time of every call.
impl CallObserver for Activity {
    fn call_started(&self, caller: &CallerKind, effect: Option<EffectClass>) {
        Activity::call_started(self, counted(caller, effect));
    }

    fn call_ended(&self, caller: &CallerKind, effect: Option<EffectClass>) {
        Activity::call_ended(self, counted(caller, effect));
    }
}

/// `integrity.run`'s arguments.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RunArgs {
    /// Start the cycles from the start, even one under way.
    #[serde(default)]
    full: bool,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

/// `integrity.run`'s answer: its job.
#[derive(Debug, Clone, Serialize, JsonSchema)]
struct RunSubmitted {
    job: JobSummary,
}

/// `integrity.run`'s job result (no path).
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct RunResult {
    pub checked_files: u64,
    pub checked_bytes: u64,
    /// The new findings.
    pub found: u64,
    pub skipped: u64,
    /// The online-only manifests skipped, whose files weren't checked.
    pub skipped_manifests: u64,
    /// Every cycle the job ran ended.
    pub cycle_done: bool,
    /// [`STOPPED_FOR_BACKUP`] when the job gave way to a backup, a restore or a reconnect.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<String>,
}

impl Integrity {
    pub fn new(parts: IntegrityParts) -> Arc<Integrity> {
        let jobs: Arc<OnceLock<Weak<Jobs>>> = Arc::new(OnceLock::new());
        let busy = {
            let (jobs, lock) = (jobs.clone(), parts.lock.clone());
            Arc::new(move || {
                lock.is_held()
                    || jobs
                        .get()
                        .and_then(Weak::upgrade)
                        .is_some_and(|jobs| jobs.busy())
            })
        };
        Arc::new(Integrity {
            failing: Mutex::default(),
            pass: Pass::new(
                parts.states.suite_db(),
                parts.probe,
                parts.fp.clone(),
                parts.clock.clone(),
            ),
            fp: parts.fp,
            hub: parts.hub,
            states: parts.states,
            activity: Activity::new(parts.clock.clone(), busy),
            clock: parts.clock,
            events: parts.events,
            lock: parts.lock,
            timing: parts.timing,
            stepping: tokio::sync::Mutex::new(()),
            checking: AtomicBool::new(false),
            jobs,
        })
    }

    /// What the dispatcher tells of every call.
    pub fn activity(&self) -> Arc<Activity> {
        self.activity.clone()
    }

    /// The core's jobs: while one is queued or runs, no idle step runs.
    pub fn set_jobs(&self, jobs: &Arc<Jobs>) {
        let _ = self.jobs.set(Arc::downgrade(jobs));
    }

    /// The suite database's target.
    fn suite_target(&self) -> Target {
        Target {
            scope: SUITE_SCOPE.to_string(),
            files: None,
            databases: vec![Database {
                path: SUITE_DB_PATH.to_string(),
                file: self.states.suite().path().to_path_buf(),
            }],
        }
    }

    /// The open workspace `open`'s target, with its manifests as its index lists them now; `None`
    /// while the index isn't finished: a cycle over its list would drop every finding.
    ///
    /// # Errors
    /// The manifests can't be listed.
    async fn workspace_target(open: &OpenWorkspace) -> Result<Option<Target>, IndexError> {
        let Some(manifests) = open.index.finished_manifests().await? else {
            return Ok(None);
        };
        Ok(Some(Target {
            scope: open.ws.id.clone(),
            files: Some(Files {
                root: open.ws.path.clone(),
                workspace_id: open.ws.id.clone(),
                manifests: manifests.iter().map(|m| m.as_str().to_string()).collect(),
            }),
            databases: vec![Database {
                path: WORKSPACE_DB_PATH.to_string(),
                file: open.state.path().to_path_buf(),
            }],
        }))
    }

    /// Where the pass's own failures are reported (QA-106): the core's own place.
    fn diagnostics(&self) -> PlacedSink {
        self.events
            .diagnostics_sink()
            .at(PlaceComponent::Process, CORE_PROCESS)
    }

    /// `scope`'s step couldn't run: `true` for the first time since one did.
    fn first_failure(&self, scope: &str) -> bool {
        self.failing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(scope.to_string())
    }

    /// `scope`'s step ran.
    fn stepped(&self, scope: &str) {
        self.failing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(scope);
        self.diagnostics()
            .passed(&codes::CORE_UPKEEP_FAILED, Op::new("integrity.step", scope));
    }

    /// One `integrity_mismatch` on `backups` for each new finding (no path).
    fn raise(&self, found: &[Kind]) {
        let at = self
            .clock
            .utc_now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        for kind in found {
            self.events.publish(
                TOPIC,
                mismatch_event(kind.as_str(), &lil_schema::time::rfc3339(at)),
            );
        }
    }

    /// Tells Diagnostics what a step of `scope` saw: each mismatch, a known one too, or that its
    /// cycle ended with none left (module docs).
    fn tell_diagnostics(&self, scope: &str, report: &Report) {
        let (component, subject) = place_of(scope);
        let diagnostics = self.events.diagnostics_sink().at(component, subject);
        for mismatch in &report.mismatched {
            diagnostics.report(
                &codes::INTEGRITY_MISMATCH,
                Op::new("integrity.compare", &mismatch.path),
                MISMATCH_MESSAGE,
                mismatch_data(mismatch),
            );
        }
        if report.clean {
            diagnostics.passed(&codes::INTEGRITY_MISMATCH, Op::of("integrity.compare"));
        }
    }

    /// Looks every [`Timing::poll`] whether an idle step may run, until `until` (module docs);
    /// first it notes the suite's database, and from here each workspace's as it opens.
    pub fn spawn_idle(self: &Arc<Self>, until: CancellationToken) {
        // Each database's clock starts when the pass first knows it: the suite's now, each
        // workspace's as it opens (those open already, now).
        let weak = Arc::downgrade(self);
        self.hub
            .set_opened_hook(Arc::new(move |open: &OpenWorkspace| {
                if let Some(me) = weak.upgrade() {
                    let scope = open.ws.id.clone();
                    let (rt, sink) = (Handle::current(), me.events.diagnostics_sink());
                    spawn_watched(&rt, sink, "integrity.know_opened", async move {
                        me.know(&scope, WORKSPACE_DB_PATH).await;
                    });
                }
            }));
        let me = self.clone();
        let (rt, sink) = (Handle::current(), self.events.diagnostics_sink());
        spawn_watched(&rt, sink, "integrity.idle_looks", async move {
            me.know(SUITE_SCOPE, SUITE_DB_PATH).await;
            for open in me.hub.opened() {
                me.know(&open.ws.id, WORKSPACE_DB_PATH).await;
            }
            loop {
                tokio::select! {
                    () = until.cancelled() => return,
                    () = tokio::time::sleep(me.timing.poll) => {}
                }
                me.idle_step(&until).await;
            }
        });
    }

    /// Notes a database of `scope` ([`Pass::know`]).
    async fn know(&self, scope: &str, path: &str) {
        let diagnostics = self.diagnostics();
        let op = Op::new("integrity.note_database", scope);
        if self.pass.know(scope, path).await.is_err() {
            // No error text: a database error may name a path (module docs).
            tracing::warn!("the integrity pass couldn't note a database; its first step will");
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                op,
                "The integrity check couldn't write down that it has a database to check; it tries again at its next step.",
                Value::Null,
            );
        } else {
            diagnostics.passed(&codes::CORE_UPKEEP_FAILED, op);
        }
    }

    /// One idle step, when the core has been idle for the pass long enough and one is due.
    async fn idle_step(&self, until: &CancellationToken) {
        // A test counts every look here, whatever holds the pass off; an error changes nothing.
        let _ = self.fp.hit("integrity.look");
        // Taken before the idle check, so a call that starts after it stops the step.
        let calls = self.activity.calls();
        let idle = self.activity.idle_for();
        if idle.is_some() {
            // A test learns here that a look found nothing holding the pass off.
            let _ = self.fp.hit("integrity.idle_look");
        }
        match idle {
            Some(idle) if idle >= self.timing.idle_after => {}
            _ => return,
        }
        let Ok(_stepping) = self.stepping.try_lock() else {
            return;
        };
        let stop: Stop = {
            let (activity, until) = (self.activity.clone(), until.clone());
            Arc::new(move || activity.calls() != calls || activity.busy() || until.is_cancelled())
        };
        let start = Start::IfDue {
            every: self.timing.cycle_every,
        };
        let mut scopes: Vec<Option<Arc<OpenWorkspace>>> =
            self.hub.opened().into_iter().map(Some).collect();
        scopes.push(None);
        for open in scopes {
            if stop() {
                return;
            }
            let scope = open.as_ref().map_or(SUITE_SCOPE, |o| o.ws.id.as_str());
            match self.pass.due(scope, start).await {
                Ok(true) => {}
                Ok(false) => continue,
                Err(e) => {
                    if self.first_failure(scope) {
                        tracing::warn!(
                            kind = e.kind(),
                            "the integrity pass couldn't read its state; the next step tries again"
                        );
                        let diagnostics = self.diagnostics();
                        diagnostics.report(
                            &codes::CORE_UPKEEP_FAILED,
                            Op::new("integrity.step", scope),
                            "The integrity check couldn't read how far it had got, so it waits and tries again.",
                            json!({"error": e.kind()}),
                        );
                    }
                    return;
                }
            }
            let target = match &open {
                Some(open) => match Self::workspace_target(open).await {
                    Ok(Some(target)) => target,
                    // The index reports its own failure; a later step looks again.
                    Ok(None) => continue,
                    // No error text: an index error may name a path (module docs).
                    Err(_) => {
                        if self.first_failure(scope) {
                            tracing::warn!(
                                "the integrity pass couldn't list a workspace's manifests; its step waits"
                            );
                            let diagnostics = self.diagnostics();
                            diagnostics.report(
                                &codes::CORE_UPKEEP_FAILED,
                                Op::new("integrity.step", scope),
                                "The integrity check couldn't list a workspace's sealed files, so it waits and tries again.",
                                Value::Null,
                            );
                        }
                        continue;
                    }
                },
                None => self.suite_target(),
            };
            match self
                .pass
                .step(&target, start, self.timing, stop.clone())
                .await
            {
                Ok(report) => {
                    self.stepped(scope);
                    self.raise(&report.found);
                    self.tell_diagnostics(scope, &report);
                    if !report.idle {
                        return;
                    }
                }
                Err(e) => {
                    if self.first_failure(scope) {
                        tracing::warn!(
                            kind = e.kind(),
                            "an integrity step couldn't save what it found; the next step checks it again"
                        );
                        let diagnostics = self.diagnostics();
                        diagnostics.report(
                            &codes::CORE_UPKEEP_FAILED,
                            Op::new("integrity.step", scope),
                            "The integrity check couldn't write down what it found, so it checks the same files again.",
                            json!({"error": e.kind()}),
                        );
                    }
                    return;
                }
            }
        }
    }

    /// `integrity.status` (module docs).
    async fn status(&self, ctx: &super::CallCtx) -> Result<Status, ErrorBody> {
        let scope = ctx
            .workspace
            .as_ref()
            .map_or_else(|| SUITE_SCOPE.to_string(), |w| w.ws.id.clone());
        let mut scopes = vec![scope.clone()];
        if scope != SUITE_SCOPE {
            scopes.push(SUITE_SCOPE.to_string());
        }
        self.pass
            .status(
                &scope,
                &scopes,
                is_owner(&ctx.session.caller),
                self.timing.db_overdue,
            )
            .await
            .map_err(|e| state_error(&e, &ctx.trace_id))
    }

    /// `integrity.run`: submits its job and answers at once.
    async fn run_tool(
        &self,
        ctx: &super::CallCtx,
        args: RunArgs,
    ) -> Result<(RunSubmitted, String), ErrorBody> {
        let spec = JobSpec {
            kind: RUN_KIND,
            lane: Lane::Cpu,
            priority: Priority::for_caller(&ctx.session.caller, false),
            module: BACKUP_MODULE.to_string(),
            args: serde_json::to_value(&args).expect("the job's arguments serialise"),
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
        let job = ctx.jobs.submit(&ctx.job_caller(), spec).await?;
        // The cpu lane runs one job at a time: this one waits for the check under way.
        if self.checking.load(Ordering::SeqCst) {
            ctx.jobs
                .set_phase_if_queued(&crate::jobs::JobId(job.job_id.clone()), WAITING);
        }
        let summary = format!("integrity job {} is {}", job.job_id, job.status.wire());
        Ok((RunSubmitted { job }, summary))
    }

    /// Waits until the first run of `open`'s index has ended, well or not, or `job` must stop: it is
    /// cancelled, or the backup lock is taken.
    async fn first_run_ended(&self, open: &OpenWorkspace, job: &JobCtx) {
        let mut cancel = job.cancel.clone();
        let taken = async {
            while !self.lock.is_held() {
                tokio::time::sleep(self.timing.poll).await;
            }
        };
        tokio::select! {
            () = open.index.ready() => {}
            _ = cancel.wait_for(|c| *c) => {}
            () = taken => {}
        }
    }

    /// `integrity.run`'s job (module docs).
    async fn run_job(&self, job: &JobCtx) -> Result<JobDone, JobFailure> {
        let trace = job.trace_id.as_str();
        let args: RunArgs = serde_json::from_value(job.spec.args.clone()).map_err(|e| {
            JobFailure::Final(ErrorBody::new(
                &codes::CORE_BUG,
                format!("integrity.run's job arguments can't be read: {e}"),
                trace,
            ))
        })?;
        // One check at a time: a run that comes while another runs says so, and waits.
        let _stepping = match self.stepping.try_lock() {
            Ok(guard) => guard,
            Err(_) => {
                job.set_phase(WAITING);
                let mut cancel = job.cancel.clone();
                tokio::select! {
                    guard = self.stepping.lock() => guard,
                    _ = cancel.wait_for(|c| *c) => {
                        return Err(JobFailure::Final(cancelled_error(trace)));
                    }
                }
            }
        };
        job.set_phase(CHECKING);
        self.checking.store(true, Ordering::SeqCst);
        let _checking = Checking(&self.checking);
        let stop: Stop = {
            let (cancel, lock) = (job.cancel.clone(), self.lock.clone());
            Arc::new(move || *cancel.borrow() || lock.is_held())
        };
        let mut result = RunResult {
            cycle_done: true,
            ..RunResult::default()
        };
        let workspace = job.workspace.clone();
        // A full run's new cycles start before anything can stop it: one that gives way at
        // once leaves them under way, and the idle pass carries them on from the start.
        if args.full {
            let scopes = workspace.iter().map(|o| o.ws.id.as_str());
            for scope in scopes.chain([SUITE_SCOPE]) {
                self.pass
                    .restart(scope)
                    .await
                    .map_err(|e| JobFailure::Final(state_error(&e, trace)))?;
            }
        }
        let parts = usize::from(workspace.is_some()) + 1;
        for part in 0..parts {
            let mut start = Start::Begin;
            loop {
                if *job.cancel.borrow() {
                    return Err(JobFailure::Final(cancelled_error(trace)));
                }
                // A backup, a restore or a reconnect waits for this job's lane: give way to it.
                if self.lock.is_held() {
                    return Ok(done(&gave_way(result)));
                }
                let target = match (&workspace, part) {
                    (Some(open), 0) => match Self::workspace_target(open).await {
                        Ok(Some(t)) => t,
                        Ok(None) if !open.index.failed() => {
                            self.first_run_ended(open, job).await;
                            continue;
                        }
                        Ok(None) => {
                            return Err(JobFailure::Final(ErrorBody::new(
                                &codes::STATE_UNAVAILABLE,
                                "The workspace's index isn't ready yet, so its sealed files can't \
                                 be listed. Try again in a moment.",
                                trace,
                            )));
                        }
                        Err(_) => {
                            return Err(JobFailure::Final(ErrorBody::new(
                                &codes::STATE_UNAVAILABLE,
                                "The workspace's index can't be read, so its sealed files can't be \
                                 listed.",
                                trace,
                            )));
                        }
                    },
                    _ => self.suite_target(),
                };
                let report: Report = self
                    .pass
                    .step(&target, start, self.timing, stop.clone())
                    .await
                    .map_err(|e| JobFailure::Final(state_error(&e, trace)))?;
                start = Start::Continue;
                self.raise(&report.found);
                self.tell_diagnostics(&target.scope, &report);
                result.checked_files += report.checked_files;
                result.checked_bytes += report.checked_bytes;
                result.found += report.found.len() as u64;
                result.skipped += report.skipped;
                result.skipped_manifests += report.skipped_manifests;
                if let Ok(cycle) = self.pass.cycle(&target.scope).await {
                    job.progress(u64::from(cycle.percent), 100, None);
                }
                if report.cycle_done || report.idle {
                    result.cycle_done &= report.cycle_done;
                    break;
                }
            }
        }
        Ok(done(&result))
    }
}

/// A job's result, ended because the backup lock was taken: its cycle is saved, and the idle
/// pass carries it on.
fn gave_way(result: RunResult) -> RunResult {
    RunResult {
        cycle_done: false,
        line: Some(STOPPED_FOR_BACKUP.to_string()),
        ..result
    }
}

fn done(result: &RunResult) -> JobDone {
    JobDone {
        structured: serde_json::to_value(result).expect("the result serialises"),
        artifacts: Vec::new(),
        record: None,
        windows: Vec::new(),
        stopped: None,
        folders: Vec::new(),
    }
}

/// `integrity.run`'s job.
#[derive(Debug, Clone)]
pub struct IntegrityJob(Arc<Integrity>);

impl IntegrityJob {
    pub fn new(integrity: &Arc<Integrity>) -> Arc<IntegrityJob> {
        Arc::new(IntegrityJob(integrity.clone()))
    }
}

impl JobHandler for IntegrityJob {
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

/// Whether a call counts for the pass's idle time (OPS-109): every call but a `read` from a
/// `ui:*` session.
pub fn counted(caller: &CallerKind, effect: Option<EffectClass>) -> bool {
    !(matches!(caller, CallerKind::Ui(_)) && effect == Some(EffectClass::Read))
}

/// Registers `integrity.status` and `integrity.run` on `reg` (module docs).
pub fn register_integrity_tools(reg: &mut Registry, integrity: &Arc<Integrity>) {
    let i = integrity.clone();
    reg.register(typed_tool(
        "integrity.status",
        "The integrity pass: when its last full cycle ended, how far the one under way is, the \
         online-only files it skipped and its findings (at most 100). Paths only for ui and cli.",
        EffectClass::Read,
        BACKUP_MODULE,
        move |ctx, _args: NoArgs| {
            let i = i.clone();
            Box::pin(async move {
                let s = i.status(ctx).await?;
                let summary = format!("{} integrity finding(s)", s.findings_total);
                Ok((s, summary))
            })
        },
    ));

    let i = integrity.clone();
    reg.register(typed_tool(
        "integrity.run",
        "Runs the integrity pass now over the session's workspace and the suite's database, or \
         a full cycle from the start: a job. It reads and reports; it never repairs.",
        EffectClass::Write,
        BACKUP_MODULE,
        move |ctx, args: RunArgs| {
            let i = i.clone();
            Box::pin(async move { i.run_tool(ctx, args).await })
        },
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: OPS-109, QA-113
    fn a_mismatch_is_kept_at_its_scope_with_no_path_or_ref() {
        assert_eq!(
            place_of("0123456789abcdef"),
            (PlaceComponent::Workspace, "0123456789abcdef")
        );
        assert_eq!(
            place_of(SUITE_SCOPE),
            (PlaceComponent::Process, CORE_PROCESS)
        );
        let sealed = Mismatch {
            kind: Kind::Changed,
            r#ref: Some("lil://0123456789abcdef/p/a@1.0.0".into()),
            path: "projects/p/assets/a/v1.0.0/sub/x.png".into(),
        };
        assert_eq!(
            mismatch_data(&sealed),
            json!({"kind": "changed", "project": "p", "asset_id": "a"})
        );
        for path in [SUITE_DB_PATH, WORKSPACE_DB_PATH] {
            let database = Mismatch {
                kind: Kind::Database,
                r#ref: None,
                path: path.into(),
            };
            assert_eq!(mismatch_data(&database), json!({"kind": "database"}));
        }
    }

    #[test] // spec: OPS-109
    fn only_an_apps_reads_dont_count() {
        let ui = CallerKind::Ui("image".into());
        assert!(!counted(&ui, Some(EffectClass::Read)));
        assert!(counted(&ui, Some(EffectClass::Write)));
        assert!(counted(&ui, None));
        for caller in [CallerKind::Cli, CallerKind::Mcp, CallerKind::Assistant] {
            assert!(counted(&caller, Some(EffectClass::Read)), "{caller:?}");
        }
    }
}
