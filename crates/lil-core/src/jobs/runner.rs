//! [`Jobs`]: submit, the lanes' dispatch, a job's run, cancel, the retry check, recovery and
//! the shutdown step (module docs of [`crate::jobs`]).
//!
//! **Locks.** One `std` mutex guards the in-memory queue (the jobs this core runs, the lanes);
//! it is never held across an `await`. Each job's state changes are serialised by its own
//! async lock, held across the row update, the jobs log line and the events, so the log and the
//! topics see a job's changes in the order the row took them. A guarded change looks at the
//! queue under that lock (job lock, then queue mutex; never the other way round).
//!
//! **Which jobs a recovery touches.** Only rows that this core isn't running: a submit writes
//! its row and then adds the job to the queue, and the recovery of a scope runs once, before
//! the first job operation in it (or before the core serves, for the suite scope), so it never
//! meets a row of this core's own run.
//!
//! **Draining** (ARCH-021 step 1). Once the lifecycle drains ([`Jobs::stop_on_drain`]), no
//! queued job starts and no interrupted job is re-run; the `jobs` blocker then counts only the
//! jobs that are running or in their completions, so a drain waits for those alone, and the
//! `PersistInterrupted` step leaves the queued rest for the next start's restart hold
//! (P4a-R41). Outside a drain, a job held by a restart alone never keeps the core up.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, Weak};
use std::time::{Duration, UNIX_EPOCH};

use lil_platform::{Clock, IdSource};
use lil_protocol::app::{QueueLane, QueueState};
use lil_protocol::codes::{self, CodeSpec};
use lil_protocol::estimate::{Estimate, UnknownReason, WallPart};
use lil_protocol::{
    ErrorBody, ErrorCategory, Outcome, RetryPolicy, SpanKind, SpanStatus, ToolOutput, args_hash,
};
use lil_schema::time::parse_rfc3339_ms;
use serde_json::{Value, json};
use tokio::sync::{OnceCell, watch};
use tokio_util::sync::CancellationToken;
use tracing::Instrument as _;

use super::estimate::{self, Estimator};
use super::kept;
use super::pause::{PauseReason, RESTART_REASON};
use super::queue::{self, Candidate};
use super::record::{self, Change, Inserted, JobRow, LiveView, RunReport};
use super::scheduler::watchdog_limit;
use super::{
    Admission, Admit, AlwaysAdmit, COMPLETION_GRACE, CancelSelector, DISK_MARGIN_BYTES, EngineKind,
    ExecWindow, FINISHED, JOB_CANCELLED, JOB_LISTED_IDS, JOB_NOT_STARTED, JOB_RESOLVED_UNKNOWN,
    JobCaller, JobCompletion, JobCtx, JobDone, JobEndHook, JobFailure, JobFilter, JobFuture,
    JobHandler, JobId, JobOrigin, JobResult, JobSpec, JobStatus, JobSummary, Lane, ListOrder,
    MAX_ATTEMPTS, MAX_CANCEL_IDS, MAX_WAIT, MoveTo, NOTHING_CHANGED, NoReservations, Priority,
    Progress, RecoveredSink, RefusedJob, Reservations, RestartHoldSink, RetriedJob, RetryBatch,
    RetryPlan, STATUS_NAMES, StartedBy, StatusSel, Substatus, Subtask, Surface, Withdraw,
    WithdrawOutcome, backoff,
};
use crate::events::{
    CORE_PROCESS, EventBus, Op, PlaceComponent, PlacedSink, SnapshotProvider, span as event_span,
};
use crate::lifecycle::{IdleBlocker, ShutdownPhase, ShutdownStep};
use crate::pipeline::apply_record;
use crate::state::{StateDb, StateError, StateRegistry};
use crate::store::{FailPoints, LogKind, Writer};
use crate::workspace::{Access, OpenWorkspace, WorkspaceHub};

/// The error a cancelled job's completions get as its outcome ([`super::is_cancelled`]).
const CANCELLED: CodeSpec = CodeSpec {
    code: JOB_CANCELLED,
    category: ErrorCategory::Cancelled,
    retry: RetryPolicy::AfterResolve,
    provisional: true,
};

/// The error a resolved `interrupted_unknown` job's completions get
/// ([`super::resolved_unknown`]).
const RESOLVED_UNKNOWN: CodeSpec = CodeSpec {
    code: JOB_RESOLVED_UNKNOWN,
    category: ErrorCategory::Cancelled,
    retry: RetryPolicy::AfterResolve,
    provisional: true,
};

/// The error the completions of a job that never started get ([`super::never_started`]).
const NOT_STARTED: CodeSpec = CodeSpec {
    code: JOB_NOT_STARTED,
    category: ErrorCategory::Cancelled,
    retry: RetryPolicy::AfterResolve,
    provisional: true,
};

/// The outcome error of a cancelled job (module docs of `CANCELLED`): handlers return it when
/// they stop on `JobCtx::cancel`.
pub fn cancelled_error(trace_id: &str) -> ErrorBody {
    ErrorBody::new(&CANCELLED, "The job was cancelled.", trace_id)
}

fn not_started(trace_id: &str) -> Outcome<ToolOutput> {
    Outcome::Error {
        error: ErrorBody::new(
            &NOT_STARTED,
            "The job never started: the core stopped first.",
            trace_id,
        ),
    }
}

/// The jobs of this core (module docs).
pub struct Jobs {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for Jobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Jobs")
            .field("active", &self.shared.queue().jobs.len())
            .finish_non_exhaustive()
    }
}

/// Where a job lives: the suite `state.db` or a workspace (its `state.db` and its jobs log).
#[derive(Clone)]
pub(crate) enum Scope {
    Suite(Arc<StateDb>),
    Workspace(Arc<OpenWorkspace>),
}

impl Scope {
    fn db(&self) -> &StateDb {
        match self {
            Scope::Suite(db) => db,
            Scope::Workspace(open) => &open.state,
        }
    }

    fn db_arc(&self) -> Arc<StateDb> {
        match self {
            Scope::Suite(db) => db.clone(),
            Scope::Workspace(open) => open.state.clone(),
        }
    }

    fn workspace(&self) -> Option<&Arc<OpenWorkspace>> {
        match self {
            Scope::Suite(_) => None,
            Scope::Workspace(open) => Some(open),
        }
    }

    /// The recovery key: `suite`, or the workspace id.
    fn key(&self) -> String {
        match self {
            Scope::Suite(_) => "suite".to_string(),
            Scope::Workspace(open) => format!("ws:{}", open.ws.id),
        }
    }
}

/// What a job keeps from its submit.
#[derive(Clone)]
struct Info {
    id: JobId,
    spec: JobSpec,
    scope: Scope,
    trace_id: String,
    reservation: Option<String>,
    retry_of: Option<String>,
    origin: Option<JobOrigin>,
    /// The row's `idem_scope` (an automatic re-run keeps it).
    idem_scope: Option<String>,
    /// Who started it (an automatic re-run keeps it).
    started_by: Option<StartedBy>,
    /// Who its store writes are for ([`Shared::job_writer`]).
    writer: Writer,
    /// Its batch and its index in it (a retry keeps them).
    batch: (String, u32),
    /// The execution windows its attempts reported (`JobCtx::add_window`), shared by every
    /// attempt and its completions.
    windows: Arc<Mutex<Vec<ExecWindow>>>,
    /// The `wall_s` part of the estimate it took at submission: the watchdog's bound
    /// (ARCH-072).
    wall: Option<WallPart>,
    /// The span it was submitted in, the tool call that queued it: each run's span links to
    /// it (QA-107, PDF-R5). `None` for a job this run of the core didn't queue.
    queued_by: Option<String>,
    /// When it was queued (Unix seconds, its row's `created`), also by an earlier core run.
    created_utc: i64,
}

/// Where a withdrawal of a job's pending prompt stands (CORE-160).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Withdrawal {
    None,
    /// [`Withdraw::withdraw`] is asking the engine.
    Deciding,
    /// The engine cancelled the pending prompt: the attempt ends and the job waits again.
    Withdrawn,
}

/// A job this core runs.
struct Active {
    info: Info,
    /// Its place in its class (CORE-160): its core-wide submission sequence, until `job.move`
    /// changes it.
    order_key: i64,
    /// Held by a restart (P4a-R41) until a resume releases it.
    restart_held: bool,
    /// The hold the job was last asked to show (`queue_paused`), and the reasons it showed.
    held_shown: bool,
    reasons_shown: Vec<String>,
    /// The row's substatus, as this core last wrote it.
    substatus: Option<Substatus>,
    withdrawal: Withdrawal,
    /// What its run reported, written with each state change.
    report: RunReport,
    /// Its newest sign of life in the current attempt (monotonic): the stall rule's clock.
    last_progress: Option<Duration>,
    /// The stall rule flagged it (ARCH-072).
    unresponsive: bool,
    /// Requeued at the head of its class (preempted, CORE-125).
    head: bool,
    overtaken: u32,
    running: bool,
    /// Its end is being recorded: the completions, the Record step, the final state.
    completing: bool,
    /// Its Record step has begun: the shutdown step leaves it to write its final state.
    recording: bool,
    cancel: watch::Sender<bool>,
    cancelling: bool,
    preempted: bool,
    /// `cancel_in_engine` was called for the current run.
    engine_cancel_sent: bool,
    /// The running attempt's context, once its handler may start.
    ctx: Option<Arc<JobCtx>>,
    progress: Option<Progress>,
    waiting_for_vram: bool,
    /// When the current attempt became `executing` (monotonic): the watchdog's start.
    exec_start: Option<Duration>,
    /// The watchdog flagged it.
    slow: bool,
    /// Its run's event span, once it runs: what the periodic checks publish its events in.
    span: Option<Arc<event_span::Span>>,
    /// When it last began to wait in the queue (Unix seconds): when it was queued, or when a
    /// preemption or a withdrawal put it back ([`Shared::held_jobs`]).
    waiting_since_utc: i64,
    /// When the restart's hold of it began (Unix seconds): its row's `queue_paused` write.
    restart_held_since_utc: Option<i64>,
}

#[derive(Default)]
struct LaneState {
    running: Option<String>,
    /// The group of the lane's last job (CORE-124).
    group: Option<String>,
    /// Its pause: the reasons set, in the order they were set (CORE-160).
    reasons: Vec<PauseReason>,
    /// The prompts the current pause withdrew from the engine.
    withdrawn: u32,
    /// When its pause began (Unix seconds): its first reason set, while one is.
    paused_since_utc: Option<i64>,
}

impl LaneState {
    /// The lane's reasons that hold a job of class `p`, by name.
    fn holding(&self, p: Priority) -> Vec<String> {
        self.reasons
            .iter()
            .filter(|r| r.scope().covers(p))
            .map(|r| r.wire().to_string())
            .collect()
    }
}

impl Active {
    /// Whether a pause may withdraw this job's prompt (CORE-160): a running suite engine job
    /// in `queued_in_engine`, without external side effects, not ending, cancelled,
    /// preempted or withdrawn already.
    fn withdrawable(&self) -> bool {
        self.running
            && !self.completing
            && !self.cancelling
            && !self.preempted
            && self.withdrawal == Withdrawal::None
            && self.substatus == Some(Substatus::QueuedInEngine)
            && self.info.spec.engine.is_some()
            && !self.info.spec.external_side_effects
    }

    /// Whether the job is queued: it doesn't run (a withdrawn one is queued again while its
    /// attempt winds down) and isn't ending.
    fn queued(&self) -> bool {
        (!self.running || self.withdrawal == Withdrawal::Withdrawn) && !self.completing
    }

    /// Its place in its lane's queue order (Appendix G "Queue position"): class, then
    /// requeued at the head of its class, then `order_key`, then `job_id`.
    fn queue_key(&self) -> (Priority, bool, i64, &str) {
        (
            self.info.spec.priority,
            !self.head,
            self.order_key,
            self.info.id.as_str(),
        )
    }

    /// Its place in `jobs.list {order: "queue"}`: its lane, then a job a restart holds after
    /// the others, then [`Active::queue_key`].
    fn place(&self) -> QueuePlace {
        let (priority, not_head, order_key, job_id) = self.queue_key();
        QueuePlace {
            lane: self.info.spec.lane.index(),
            held: self.restart_held,
            priority,
            not_head,
            order_key,
            job_id: job_id.to_string(),
        }
    }

    /// The reasons that hold this queued job (none for a job that runs or ends; a withdrawn
    /// one is queued again while its attempt winds down).
    fn hold_reasons(&self, lane: &LaneState) -> Vec<String> {
        if !self.queued() {
            return Vec::new();
        }
        let mut reasons = lane.holding(self.info.spec.priority);
        if self.restart_held {
            reasons.push(RESTART_REASON.to_string());
        }
        reasons
    }
}

#[derive(Default)]
struct Queue {
    jobs: HashMap<String, Active>,
    lanes: [LaneState; 2],
    /// Set by the `PersistInterrupted` step: nothing starts or finishes any more.
    closed: bool,
    /// What the admission was last told: a job runs or waits for VRAM.
    busy: bool,
    /// The newest core-wide submission key (Appendix G "Queue order"): above every key of
    /// the jobs this core queued.
    last_order: i64,
    /// Each lane's `QueueState` as `jobs` last got it; `None`: never published, so an idle
    /// lane's.
    published: [Option<QueueState>; 2],
}

/// A queued job's place in `jobs.list {order: "queue"}`, compared field by field in this
/// order; its text form is the queue order's cursor (`q.<lane>.<held>.<class>.<not head>.
/// <order_key>.<job_id>`), so a page goes on after the last job's place even when the queue
/// changed meanwhile.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct QueuePlace {
    lane: usize,
    /// Held by a restart: listed after the lane's other jobs.
    held: bool,
    priority: Priority,
    not_head: bool,
    order_key: i64,
    job_id: String,
}

impl QueuePlace {
    fn cursor(&self) -> String {
        format!(
            "q.{}.{}.{}.{}.{}.{}",
            self.lane,
            u8::from(self.held),
            self.priority.wire(),
            u8::from(self.not_head),
            self.order_key,
            self.job_id
        )
    }

    fn parse(cursor: &str) -> Option<QueuePlace> {
        let mut parts = cursor.strip_prefix("q.")?.splitn(6, '.');
        let flag = |p: Option<&str>| match p? {
            "0" => Some(false),
            "1" => Some(true),
            _ => None,
        };
        let lane = parts
            .next()?
            .parse()
            .ok()
            .filter(|l: &usize| *l < Lane::ALL.len())?;
        let held = flag(parts.next())?;
        let priority = Priority::parse(parts.next()?)?;
        let not_head = flag(parts.next())?;
        let order_key = parts.next()?.parse().ok()?;
        let job_id = parts.next().filter(|id| !id.is_empty())?.to_string();
        Some(QueuePlace {
            lane,
            held,
            priority,
            not_head,
            order_key,
            job_id,
        })
    }
}

/// A state change applies only while the job, as the queue holds it, passes this check.
type Guard = fn(&Active) -> bool;

/// The state behind [`Jobs`], shared with its tasks and each [`JobCtx`].
pub(crate) struct Shared {
    states: Arc<StateRegistry>,
    hub: Arc<WorkspaceHub>,
    events: Arc<EventBus>,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdSource>,
    failpoints: Arc<FailPoints>,
    handlers: RwLock<HashMap<&'static str, Arc<dyn JobHandler>>>,
    admission: RwLock<Arc<dyn Admission>>,
    completions: RwLock<Vec<Arc<dyn JobCompletion>>>,
    /// Told the jobs each recovery held, when it held any (P4a-R41: the restart hold's toast).
    restart_sink: RwLock<Option<RestartHoldSink>>,
    /// Told each workspace once its jobs were recovered.
    recovered_sink: RwLock<Option<RecoveredSink>>,
    /// Told of each job's end before its final row is written (the notifier's foreground
    /// check, P4a-R7).
    end_hook: RwLock<Option<JobEndHook>>,
    /// The execution windows of the jobs that ended `interrupted_unknown` in this core run,
    /// for their completions when you resolve them (after a restart they are gone).
    unknown_windows: Mutex<HashMap<String, Arc<Mutex<Vec<ExecWindow>>>>>,
    reservations: RwLock<Arc<dyn Reservations>>,
    /// The lifecycle's drain token ([`Jobs::stop_on_drain`]).
    drain: RwLock<Option<CancellationToken>>,
    preempt: AtomicBool,
    queue: Mutex<Queue>,
    /// Bumped on every state change and whenever a job leaves the queue (`job.wait`, the
    /// shutdown step's wait).
    changed: watch::Sender<u64>,
    recovered: Mutex<HashMap<String, Arc<OnceCell<()>>>>,
    /// The order counter was raised to the suite `state.db`'s high-water mark.
    order_seeded: OnceCell<()>,
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// The engine ids of the jobs taken up again from an earlier core run (ruling P3-R21):
    /// their prompts are the suite's, not outside ones.
    adopted: Mutex<HashSet<String>>,
    /// Who withdraws a pending prompt, per engine (CORE-160).
    withdrawers: RwLock<HashMap<EngineKind, Arc<dyn Withdraw>>>,
    /// The stall rule's time (ARCH-072): 30 s, or `LIL_TEST_STALL_SECS` on a test channel.
    stall_after: RwLock<Duration>,
    /// The estimate a job takes at submission (CORE-161); none: no estimate.
    estimator: RwLock<Option<Arc<Estimator>>>,
}

/// The stall rule's time (ARCH-072): a running job that reported nothing this long is shown
/// `unresponsive`.
pub const STALL_AFTER: Duration = Duration::from_secs(30);
/// How often the stall rule is checked (P4a-R33).
pub const STALL_CHECK_EVERY: Duration = Duration::from_secs(5);
/// The most JSON a `jobs.list` page's jobs take: the page ends before it (Appendix G), so the
/// result stays under the 4 MiB line cap (ARCH-025).
pub const LIST_PAGE_BYTES: usize = 3 * 1024 * 1024;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn read<T: Clone>(m: &RwLock<T>) -> T {
    m.read().unwrap_or_else(PoisonError::into_inner).clone()
}

fn state_unavailable(e: &StateError, trace_id: &str) -> ErrorBody {
    tracing::error!(answered = true, trace_id, error = %e, "state.db failed during a job operation");
    ErrorBody::new(
        &codes::STATE_UNAVAILABLE,
        "The core's state database is not available; retry with the same idempotency key.",
        trace_id,
    )
}

/// Whether `caller` sees a job result's paths: `ui:*` and `cli` (Appendix L "Paths").
fn is_owner(caller: &lil_protocol::CallerKind) -> bool {
    matches!(
        caller,
        lil_protocol::CallerKind::Ui(_) | lil_protocol::CallerKind::Cli
    )
}

fn job_unknown(id: &str, trace_id: &str) -> ErrorBody {
    ErrorBody::new(
        &codes::JOB_UNKNOWN,
        format!("There is no job {id:?} here."),
        trace_id,
    )
}

fn params_invalid(message: String, trace_id: &str) -> ErrorBody {
    ErrorBody::new(&codes::PARAMS_INVALID, message, trace_id)
}

/// The tool an agent retries a finished job with (CORE-146; `jobs` names no `tools` item).
const JOB_RETRY_TOOL: &str = "job.retry";
/// The UI action that retries a finished job ("Retry the job").
pub const RETRY_ACTION: &str = "retry_job";

/// How a finished job's error is retried ([`job_error`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RetryHow {
    /// The core re-runs it itself (an interrupted `agent` job's one re-run).
    Rerun,
    /// After the fix, with `job.retry`.
    ByJobRetry,
    /// After you resolve it (or only you can retry it): no `job.retry` hint.
    Resolve,
}

/// The error a finished job keeps (Appendix F "Retries and recovery"; QA-004, QA-007). Its
/// `retry` is about the job, never about sending the call that made it again: that call's
/// idempotency key gives back this same job (CORE-016). `auto` only while the core re-runs it
/// itself; `never` stays `never`; anything else is `after_resolve`, and with
/// [`RetryHow::ByJobRetry`] `fix.agent_hint` is `job.retry {job_id}` unless the error names a
/// fix of its own.
fn job_error(mut error: ErrorBody, job_id: &str, how: RetryHow) -> ErrorBody {
    if error.retry == RetryPolicy::Never {
        return error;
    }
    if how == RetryHow::Rerun {
        error.retry = RetryPolicy::Auto;
        return error;
    }
    error.retry = RetryPolicy::AfterResolve;
    if how == RetryHow::ByJobRetry {
        let hint = lil_protocol::AgentHint {
            tool: JOB_RETRY_TOOL.to_string(),
            arguments: json!({ "job_id": job_id }),
        };
        match &mut error.fix {
            // A fix of its own other than "Retry the job" (paid work's out of memory: "Show
            // the job") gets no `job.retry` hint (plan 4a ruling, 2026-10-24).
            Some(fix) if fix.ui_action.id != RETRY_ACTION => {}
            Some(fix) => {
                fix.agent_hint.get_or_insert(hint);
            }
            None => {
                error.fix = Some(lil_protocol::Fix {
                    ui_action: lil_protocol::UiAction {
                        id: RETRY_ACTION.to_string(),
                        label: "Retry the job".to_string(),
                    },
                    agent_hint: Some(hint),
                    user_hint: None,
                });
            }
        }
    }
    error
}

/// How the error of a job that ends `failed` or `interrupted` is retried: by `job.retry` when
/// a tool call made it and an agent may retry it (ruling P3-R21: never one with external
/// side effects that was interrupted), else only after you resolve it.
fn retry_of_end(origin: bool, external_side_effects: bool, interrupted: bool) -> RetryHow {
    if origin && !(interrupted && external_side_effects) {
        RetryHow::ByJobRetry
    } else {
        RetryHow::Resolve
    }
}

/// The error a recovery or the shutdown step gives a job it marks `interrupted` or
/// `interrupted_unknown` (Appendix F): any earlier attempt's transient error is replaced.
fn stopped_error(row: &JobRow, how: RetryHow) -> ErrorBody {
    let error = ErrorBody::new(
        &codes::CORE_DRAINING,
        "The core stopped while this job ran.",
        &row.trace_id,
    );
    job_error(error, &row.job_id, how)
}

/// How a run ends.
enum End {
    Succeeded(JobDone),
    Failed(ErrorBody),
    Cancelled,
    Interrupted {
        error: ErrorBody,
        salvaged: Vec<lil_protocol::FileRef>,
    },
    Unknown(ErrorBody),
}

/// A new job for [`Shared::submit_new`].
struct NewJob {
    spec: JobSpec,
    trace_id: String,
    /// The idempotency scope and key.
    idem: Option<(String, String)>,
    /// The submitting caller's `<caller kind>|<workspace id or none>`, kept on the row even
    /// without a key (the meter's `caller_kind`, CORE-069).
    caller_scope: Option<String>,
    reservation: Option<String>,
    /// Whose reservation it is: the call id, or the job a re-run replaces.
    owner: String,
    retry_of: Option<String>,
    origin: Option<JobOrigin>,
    started_by: Option<StartedBy>,
    /// Its batch and index: a retry's are the job's it retries (`None`: a new batch, whose
    /// index is the job's place in its submit).
    batch: Option<(String, u32)>,
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        lock(&self.queue)
    }

    /// Tells the admission, under the queue's lock (so the calls keep the queue's order),
    /// when whether any job runs or waits for VRAM changed.
    fn tell_busy(&self, q: &mut Queue) {
        let busy = q.jobs.values().any(|a| a.running || a.waiting_for_vram);
        if busy != q.busy {
            q.busy = busy;
            read(&self.admission).busy(busy);
        }
    }

    pub(crate) fn failpoints(&self) -> &Arc<FailPoints> {
        &self.failpoints
    }

    fn now(&self) -> i64 {
        self.clock
            .utc_now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
    }

    fn handler(&self, kind: &str) -> Option<Arc<dyn JobHandler>> {
        self.handlers
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(kind)
            .cloned()
    }

    /// The registered name of `kind` (a [`JobSpec`] holds a `&'static str`).
    fn static_kind(&self, kind: &str) -> Option<&'static str> {
        self.handlers
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get_key_value(kind)
            .map(|(k, _)| *k)
    }

    fn reservations(&self) -> Arc<dyn Reservations> {
        read(&self.reservations)
    }

    /// Whether the lifecycle drains (module docs, "Draining").
    fn draining(&self) -> bool {
        self.drain
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_some_and(CancellationToken::is_cancelled)
    }

    fn job_lock(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        lock(&self.locks).entry(id.to_string()).or_default().clone()
    }

    /// Returns once a state change of the job that is being announced is done (its jobs log
    /// line and events): they happen under the job's lock, after the row's update.
    async fn announced(&self, id: &str) {
        let held = lock(&self.locks).get(id).cloned();
        if let Some(held) = held {
            drop(held.lock().await);
        }
    }

    fn scope_of(&self, caller: &JobCaller) -> Scope {
        match &caller.workspace {
            Some(open) => Scope::Workspace(open.clone()),
            None => Scope::Suite(self.states.suite_db()),
        }
    }

    /// What a job this core runs shows on top of its row.
    fn live_of(&self, id: &str) -> Option<LiveView> {
        let q = self.queue();
        let a = q.jobs.get(id)?;
        Some(LiveView {
            progress: a.progress.clone(),
            report: Some(a.report.clone()),
            unresponsive: a.unresponsive,
            pause_reasons: a.hold_reasons(&q.lanes[a.info.spec.lane.index()]),
            queue_position: Self::queue_position(&q, a),
        })
    }

    /// `a`'s 0-based place among its lane's queued jobs of every scope that the lane
    /// dispatches in their turn, when it is one of them (Appendix G "Queue position"): a job a
    /// restart holds is never picked until it is released, so it has no place and isn't
    /// counted ahead of another; a lane reason holds every job of its classes alike, so a job it
    /// holds keeps its place.
    fn queue_position(q: &Queue, a: &Active) -> Option<u32> {
        let in_turn = |o: &Active| o.queued() && !o.restart_held;
        if !in_turn(a) {
            return None;
        }
        let mine = a.queue_key();
        let ahead = q
            .jobs
            .values()
            .filter(|o| o.info.spec.lane == a.info.spec.lane && in_turn(o) && o.queue_key() < mine)
            .count();
        Some(u32::try_from(ahead).unwrap_or(u32::MAX))
    }

    /// `scope`'s jobs this core holds queued, with their places, in `jobs.list {order:
    /// "queue"}` order ([`QueuePlace`]).
    fn queued_in_order(&self, scope: &Scope) -> Vec<(QueuePlace, String)> {
        let q = self.queue();
        let key = scope.key();
        let mut queued: Vec<(QueuePlace, String)> = q
            .jobs
            .values()
            .filter(|a| a.queued() && a.info.scope.key() == key)
            .map(|a| (a.place(), a.info.id.to_string()))
            .collect();
        queued.sort();
        queued
    }

    /// The summaries of `rows`' first jobs, at most `limit`, ending before their JSON passes
    /// [`LIST_PAGE_BYTES`] (always at least one when there is one): ARCH-025's line cap. Each is
    /// [`JobSummary::listed`], its unbounded fields cut, and is measured as `jobs.list` shows it
    /// (a stub of [`JOB_LISTED_IDS`] past `ROW_LISTED_BYTES`), so no one row passes the budget.
    fn page(&self, rows: &[JobRow], limit: usize, owner: bool) -> Vec<JobSummary> {
        let mut page = Vec::new();
        let mut bytes = 0;
        for row in rows.iter().take(limit) {
            let summary = self.summary_as(row, owner).listed();
            let size = serde_json::to_string(&lil_protocol::listed_row(&summary, JOB_LISTED_IDS))
                .expect("a job summary serialises")
                .len()
                + 1;
            if !page.is_empty() && bytes + size > LIST_PAGE_BYTES {
                break;
            }
            bytes += size;
            page.push(summary);
        }
        page
    }

    fn summary(&self, row: &JobRow) -> JobSummary {
        row.summary(self.live_of(&row.job_id).as_ref())
    }

    /// [`Shared::summary`] as `caller` reads it: with the result's paths for a `ui:*` or `cli`
    /// caller only (Appendix L "Paths", [`record::OWNER_ONLY`]).
    fn summary_as(&self, row: &JobRow, owner: bool) -> JobSummary {
        row.summary_as(self.live_of(&row.job_id).as_ref(), owner)
    }

    /// A job's summary as its submission returns it: one a lane's reason holds already shows
    /// `queue_paused` with those reasons, its `status_seq` ending in that step, as its row does a
    /// moment later, so the result never says `waiting` first.
    fn submitted_summary(&self, row: &JobRow) -> JobSummary {
        let live = self.live_of(&row.job_id);
        let held = live.as_ref().is_some_and(|l| !l.pause_reasons.is_empty());
        if held && row.substatus == Some(Substatus::Waiting) {
            let mut shown = JobRow {
                substatus: Some(Substatus::QueuePaused),
                ..row.clone()
            };
            record::push_step(
                &mut shown.status_seq,
                shown.status,
                shown.substatus,
                shown.updated_utc,
            );
            return shown.summary(live.as_ref());
        }
        row.summary(live.as_ref())
    }

    /// Publishes the job's summary on `jobs` and `job:<id>` with no state change (its phase or
    /// its pause reasons changed): no jobs log line.
    async fn announce_live(&self, id: &str, scope: &Scope) {
        let lock = self.job_lock(id);
        let _serial = lock.lock().await;
        let Ok(Some(row)) = record::get(scope.db(), id).await else {
            return;
        };
        if row.status.is_final() {
            return;
        }
        let job = serde_json::to_value(self.summary(&row)).expect("a job summary serialises");
        self.events
            .publish("jobs", json!({"kind": "job", "job": job.clone()}));
        self.events
            .publish(&format!("job:{id}"), json!({"kind": "status", "job": job}));
    }

    /// Where a failure of a scope's jobs is reported: its workspace, else the core's process.
    fn diagnostics(&self, workspace: Option<&Arc<OpenWorkspace>>) -> PlacedSink {
        match workspace {
            Some(open) => open.store.diagnostics().clone(),
            None => self
                .events
                .diagnostics_sink()
                .at(PlaceComponent::Process, CORE_PROCESS),
        }
    }

    /// The jobs log line, the events and the `job.wait` wake-up for `row`'s new state.
    async fn announce(&self, open: Option<&Arc<OpenWorkspace>>, row: &JobRow) {
        if let Some(open) = open {
            match open.store.append_log(LogKind::Jobs, row.log_record()).await {
                Ok(_) => open
                    .store
                    .diagnostics()
                    .passed(&codes::CORE_RECORD_FAILED, Op::of("jobs.log_line")),
                Err(e) => {
                    tracing::warn!(job_id = %row.job_id, error = %e, "a jobs log line could not be written");
                    let diagnostics = open.store.diagnostics();
                    diagnostics.report(
                &codes::CORE_RECORD_FAILED, Op::of("jobs.log_line"),
                &format!("A job's change of state could not be added to the workspace's jobs log, and it is not added later: {e}"),
                json!({"job_id": row.job_id, "status": row.status}),
            );
                }
            }
        }
        let job = serde_json::to_value(self.summary(row)).expect("a job summary serialises");
        self.events
            .publish("jobs", json!({"kind": "job", "job": job.clone()}));
        self.events.publish(
            &format!("job:{}", row.job_id),
            json!({"kind": "status", "job": job}),
        );
        self.changed.send_modify(|n| *n += 1);
    }

    /// Applies `c` to the job (a guarded update: never out of a final status), then
    /// announces it: the row after it, `None` when nothing changed (the row is final or gone,
    /// or `guard` refused it; a guard refuses a job this core doesn't run).
    /// `jobs.after_submitting` fires when the substatus becomes `submitting`.
    async fn apply_checked(
        &self,
        id: &str,
        scope: &Scope,
        c: Change,
        guard: Option<Guard>,
    ) -> Result<Option<JobRow>, StateError> {
        let lock = self.job_lock(id);
        let _serial = lock.lock().await;
        let mut c = c;
        {
            let q = self.queue();
            let a = q.jobs.get(id);
            if let Some(guard) = guard
                && !a.is_some_and(guard)
            {
                return Ok(None);
            }
            // What its run reported goes with the change (Appendix G "Jobs").
            if c.report.is_none() {
                c.report = a.map(|a| a.report.clone());
            }
        }
        let submitting = c.substatus == Some(Some(Substatus::Submitting));
        let Some((before, row)) = record::update(scope.db(), id, c, self.now()).await? else {
            return Ok(None);
        };
        // The watchdog times only executing: any other substatus (retrying, cancelling,
        // ingesting) stops its clock, and the next `executing` starts it again.
        if let Some(a) = self.queue().jobs.get_mut(id) {
            a.substatus = row.substatus;
            if row.substatus != Some(Substatus::Executing) {
                a.exec_start = None;
            } else if a.exec_start.is_none() {
                a.exec_start = Some(self.clock.monotonic());
            }
        }
        self.announce(scope.workspace(), &row).await;
        if submitting
            && before != Some(Substatus::Submitting)
            && let Err(e) = self.failpoints.hit("jobs.after_submitting")
        {
            tracing::info!(job_id = id, error = %e, "fail point jobs.after_submitting");
        }
        Ok(Some(row))
    }

    /// [`Shared::apply_checked`], with a write error logged.
    async fn apply(
        &self,
        id: &str,
        scope: &Scope,
        c: Change,
        guard: Option<Guard>,
    ) -> Option<JobRow> {
        match self.apply_checked(id, scope, c, guard).await {
            Ok(row) => {
                self.diagnostics(scope.workspace())
                    .passed(&codes::CORE_RECORD_FAILED, Op::of("jobs.write_state"));
                row
            }
            Err(e) => {
                tracing::error!(job_id = id, error = %e, "a job's state change could not be written");
                let diagnostics = self.diagnostics(scope.workspace());
                diagnostics.report(
                    &codes::CORE_RECORD_FAILED, Op::of("jobs.write_state"),
                    &format!("A job's new state could not be written down, so Jobs may show an old one until the core starts again: {e}"),
                    json!({"job_id": id}),
                );
                None
            }
        }
    }

    /// The context a job's completions get for `row`, outside a run (recovery, the shutdown
    /// step, resolving an `interrupted_unknown` job). `None` (logged) when no handler runs its
    /// kind any more.
    async fn ctx_from_row(self: &Arc<Self>, row: &JobRow, scope: &Scope) -> Option<JobCtx> {
        let Some(kind) = self.static_kind(&row.kind) else {
            tracing::error!(job_id = %row.job_id, kind = %row.kind, "no handler runs this kind any more; the job's completions can't run");
            let diagnostics = self.diagnostics(scope.workspace());
            diagnostics.report(
                &codes::CORE_RECORD_FAILED, Op::new("jobs.handler_for_kind", &row.kind),
                &format!("No part of the suite runs jobs of kind {} any more, so a job's usage and set-aside spending can't be settled.", row.kind),
                json!({"job_id": row.job_id, "job_kind": row.kind}),
            );
            return None;
        };
        self.diagnostics(scope.workspace()).passed(
            &codes::CORE_RECORD_FAILED,
            Op::new("jobs.handler_for_kind", &row.kind),
        );
        Some(JobCtx {
            id: JobId(row.job_id.clone()),
            spec: row.spec(kind),
            attempt: row.attempt,
            trace_id: row.trace_id.clone(),
            workspace: scope.workspace().cloned(),
            events: self.events.clone(),
            cancel: watch::Sender::new(false).subscribe(),
            state: scope.db_arc(),
            reservation: row.reservation.clone(),
            windows: Arc::default(),
            jobs: self.clone(),
            writer: self.row_writer(row, scope).await,
        })
    }

    /// [`Shared::job_writer`] of the row `row`.
    async fn row_writer(&self, row: &JobRow, scope: &Scope) -> Writer {
        self.job_writer(scope, row.started_by.as_ref(), row.retry_of.as_deref())
            .await
    }

    /// Who a job's store writes are for (CORE-040; P4b-R29): its `started_by`'s
    /// ([`StartedBy::writer`]); a retry's is the stricter of that and the writer of the job it
    /// retries, `retry_of` followed to the first job that isn't a retry, so it is `Owner` only
    /// when every job on the way is yours (`job.retry` runs the original arguments again, and an
    /// agent's retry of your job is still an agent's). A job on the way that can't be read gives
    /// `Other` (fail closed).
    async fn job_writer(
        &self,
        scope: &Scope,
        started_by: Option<&StartedBy>,
        retry_of: Option<&str>,
    ) -> Writer {
        if StartedBy::writer(started_by) != Writer::Owner {
            return Writer::Other;
        }
        let mut next = retry_of.map(str::to_string);
        while let Some(of) = next {
            match record::get(scope.db(), &of).await {
                Ok(Some(row)) if StartedBy::writer(row.started_by.as_ref()) == Writer::Owner => {
                    next = row.retry_of;
                }
                Ok(_) => return Writer::Other,
                Err(e) => {
                    tracing::info!(job_id = %of, error = %e, "the job a retry retries can't be read; its writes are an agent's");
                    return Writer::Other;
                }
            }
        }
        Writer::Owner
    }

    /// Tells the completions that `ctx`'s job started ([`JobCompletion::started`]), in
    /// registration order.
    async fn run_started(&self, ctx: &JobCtx) {
        for c in read(&self.completions) {
            c.started(ctx).await;
        }
    }

    /// Runs the completions, in registration order.
    async fn run_completions(
        &self,
        ctx: &JobCtx,
        outcome: &Outcome<ToolOutput>,
        done: Option<&JobDone>,
    ) {
        for c in read(&self.completions) {
            c.completed(ctx, outcome, done).await;
        }
    }

    /// The recovery of one scope (ARCH-022): every row without a final status that this core
    /// isn't running becomes `interrupted`, or `interrupted_unknown` when it has external side
    /// effects and its work may have happened ([`interrupt_change`], rulings P3-R21 and
    /// P3-R29). A row already `interrupted_unknown` stays as it is. The
    /// completions of a job that never started run with a [`super::never_started`] outcome
    /// (its reservation is released); one that had started keeps its reservation.
    ///
    /// The restart hold (P4a-R41, an exception to ARCH-022's first sentence): a job that never
    /// reached an engine ([`holdable`]) stays queued instead, in `queue_paused` with the reason
    /// `restart`, keeping its reservation; it runs only once a resume releases it.
    async fn recover_rows(self: &Arc<Self>, scope: &Scope) -> Result<Vec<JobId>, StateError> {
        let mut held: Vec<(Priority, i64, JobId)> = Vec::new();
        let marked = self.recover_rows_into(scope, &mut held).await;
        // What was held is reported even when the recovery then failed: those jobs are queued,
        // and the recovery tried again skips them.
        if !held.is_empty() {
            // A job held past 10 minutes is the `job_held` detector's finding (QA-109); the
            // restart hold's toast tells you now.
            tracing::info!(
                count = held.len(),
                scope = %scope.key(),
                "jobs of an earlier core run that never started are held; they run once you resume them"
            );
            held.sort();
            self.publish_queues();
            let held: Vec<JobId> = held.into_iter().map(|(_, _, id)| id).collect();
            let sink = read(&self.restart_sink);
            if let Some(sink) = sink {
                sink(held);
            }
        }
        marked
    }

    /// [`Shared::recover_rows`]' pass over the rows: the jobs it marked; each job it held is
    /// pushed to `held` as it is held.
    async fn recover_rows_into(
        self: &Arc<Self>,
        scope: &Scope,
        held: &mut Vec<(Priority, i64, JobId)>,
    ) -> Result<Vec<JobId>, StateError> {
        let rows = record::open_rows(scope.db()).await?;
        let mine: HashSet<String> = self.queue().jobs.keys().cloned().collect();
        let mut marked = Vec::new();
        for row in rows {
            if mine.contains(&row.job_id) || row.substatus == Some(Substatus::InterruptedUnknown) {
                continue;
            }
            if self.adopt(&row, scope).await {
                continue;
            }
            if self.hold(&row, scope).await? {
                held.push((row.priority, row.order_key, JobId(row.job_id.clone())));
                continue;
            }
            let c = interrupt_change(&row, self.now());
            if let Some((before, after)) =
                record::update(scope.db(), &row.job_id, c, self.now()).await?
            {
                tracing::info!(job_id = %after.job_id, substatus = ?after.substatus, "a job of an earlier core run is interrupted; it doesn't run again");
                self.announce(scope.workspace(), &after).await;
                if never_ran(before)
                    && let Some(ctx) = self.ctx_from_row(&after, scope).await
                {
                    self.run_completions(&ctx, &not_started(&after.trace_id), None)
                        .await;
                }
                marked.push(JobId(after.job_id));
            }
        }
        Ok(marked)
    }

    /// The restart hold of one row ([`Shared::recover_rows`]): `true` when the job is queued
    /// again, held, and shown `queue_paused`.
    async fn hold(self: &Arc<Self>, row: &JobRow, scope: &Scope) -> Result<bool, StateError> {
        if !self.restart_holds(row, scope).await || self.draining() {
            return Ok(false);
        }
        let Some(kind) = self.static_kind(&row.kind) else {
            return Ok(false);
        };
        let info = Info {
            id: JobId(row.job_id.clone()),
            spec: row.spec(kind),
            scope: scope.clone(),
            trace_id: row.trace_id.clone(),
            reservation: row.reservation.clone(),
            retry_of: row.retry_of.clone(),
            origin: row.origin.clone(),
            idem_scope: row.idem_scope.clone(),
            started_by: row.started_by.clone(),
            writer: self.row_writer(row, scope).await,
            batch: (row.batch_id.clone(), row.batch_index),
            windows: Arc::default(),
            wall: row.estimate.as_ref().and_then(|e| e.wall_s.clone()),
            queued_by: None,
            created_utc: row.created_utc,
        };
        if !self.enqueue_held(info, row) {
            return Ok(false);
        }
        if row.substatus != Some(Substatus::QueuePaused) {
            let shown: Guard = |a| a.restart_held && !a.running && !a.completing;
            self.apply_checked(
                &row.job_id,
                scope,
                Change::to(Substatus::QueuePaused),
                Some(shown),
            )
            .await?;
        } else {
            self.announce_live(&row.job_id, scope).await;
        }
        Ok(true)
    }

    /// Recovers `scope` once (module docs): the jobs it marked, empty on every later call. A
    /// read-only workspace is left as it is.
    /// Ruling P3-R21: a job with external side effects that an earlier core left in its
    /// engine (`queued_in_engine`, `executing` or `ingesting`, with an `external_id`) is
    /// taken up again rather than marked: its handler asks the engine about that id first
    /// (CORE-120), follows a prompt that is still there, ingests one that finished, and ends
    /// any other `interrupted_unknown`; it never posts it again. `true` when it was queued.
    async fn adopt(self: &Arc<Self>, row: &JobRow, scope: &Scope) -> bool {
        let in_engine = matches!(
            row.substatus,
            Some(Substatus::QueuedInEngine | Substatus::Executing | Substatus::Ingesting)
        );
        if !(row.external_side_effects
            && in_engine
            && row.external_id.is_some()
            && row.engine.is_some()
            && !self.draining())
        {
            return false;
        }
        let Some(kind) = self.static_kind(&row.kind) else {
            return false;
        };
        tracing::info!(job_id = %row.job_id, external_id = ?row.external_id, "a job with external side effects of an earlier core run is taken up again in its engine");
        if let Some(id) = &row.external_id {
            lock(&self.adopted).insert(id.clone());
        }
        let info = Info {
            id: JobId(row.job_id.clone()),
            spec: row.spec(kind),
            scope: scope.clone(),
            trace_id: row.trace_id.clone(),
            reservation: row.reservation.clone(),
            retry_of: row.retry_of.clone(),
            origin: row.origin.clone(),
            idem_scope: row.idem_scope.clone(),
            started_by: row.started_by.clone(),
            writer: self.row_writer(row, scope).await,
            batch: (row.batch_id.clone(), row.batch_index),
            windows: Arc::default(),
            wall: row.estimate.as_ref().and_then(|e| e.wall_s.clone()),
            queued_by: None,
            created_utc: row.created_utc,
        };
        self.enqueue(info, false, row.order_key)
    }

    async fn ensure_recovered(self: &Arc<Self>, scope: &Scope) -> Result<Vec<JobId>, StateError> {
        if let Scope::Workspace(open) = scope
            && open.access == Access::ReadOnly
        {
            return Ok(Vec::new());
        }
        let cell = lock(&self.recovered)
            .entry(scope.key())
            .or_default()
            .clone();
        let mut marked = Vec::new();
        let mut now = false;
        cell.get_or_try_init(|| async {
            marked = self.recover_rows(scope).await?;
            now = true;
            Ok::<(), StateError>(())
        })
        .await?;
        if now && let Scope::Workspace(open) = scope {
            let sink = read(&self.recovered_sink);
            if let Some(sink) = sink {
                sink(open);
            }
        }
        Ok(marked)
    }

    /// New job rows, queued (ARCH-034): written in one transaction and logged before any can
    /// start, and the call's reservation handed over to the first. Jobs submitted together
    /// share one batch (P4a-R13), in submission order; a retry keeps the batch and the index of
    /// the job it retries. A job that holds the first one's `idem` already is returned instead
    /// (with every job of its batch) when its arguments match (and the new call's reservation
    /// is released: it submitted nothing), else `idempotency.conflict` (CORE-016).
    async fn submit_many(
        self: &Arc<Self>,
        scope: &Scope,
        news: Vec<NewJob>,
    ) -> Result<Vec<JobRow>, ErrorBody> {
        let Some(first) = news.first() else {
            return Ok(Vec::new());
        };
        let trace_id = first.trace_id.clone();
        let trace_id = trace_id.as_str();
        if self.queue().closed {
            return Err(ErrorBody::new(
                &codes::CORE_DRAINING,
                "The core is shutting down. Retry with the same idempotency key once it runs again.",
                trace_id,
            ));
        }
        if let Some(missing) = news.iter().find(|n| self.handler(n.spec.kind).is_none()) {
            return Err(ErrorBody::new(
                &codes::CORE_BUG,
                format!(
                    "No handler runs jobs of kind {:?}. This is a bug in LILITH.",
                    missing.spec.kind
                ),
                trace_id,
            ));
        }
        let now = self.now();
        // A new batch only for jobs that don't keep one (a retry keeps its job's).
        let new_batch = if news.iter().any(|n| n.batch.is_none()) {
            self.ids.id("b")
        } else {
            String::new()
        };
        let (reservation, owner) = (first.reservation.clone(), first.owner.clone());
        let first_hash = args_hash(&json!({"kind": first.spec.kind, "args": first.spec.args}));
        let estimates = self.estimates(&news).await;
        let keys = self.order_keys(news.len()).await;
        let mut rows = Vec::with_capacity(news.len());
        let mut infos = Vec::with_capacity(news.len());
        for ((i, new), (estimate_key, estimate)) in news.into_iter().enumerate().zip(estimates) {
            let NewJob {
                spec,
                trace_id,
                idem,
                caller_scope,
                reservation,
                owner: _,
                retry_of,
                origin,
                started_by,
                batch,
            } = new;
            let hash = args_hash(&json!({"kind": spec.kind, "args": spec.args}));
            let id = self.ids.id("j");
            let (key_scope, idem_key) = idem.unzip();
            let idem_scope = key_scope.or(caller_scope);
            // A re-run of a job whose withdrawn prompt was never known gone keeps its id, so its
            // first post waits for that prompt (Appendix G "Withdrawal").
            let withdrawn_id = match &retry_of {
                Some(of) => record::get(scope.db(), of)
                    .await
                    .map_err(|e| state_unavailable(&e, &trace_id))?
                    .and_then(|r| r.withdrawn_id),
                None => None,
            };
            let (batch_id, batch_index) =
                batch.unwrap_or_else(|| (new_batch.clone(), u32::try_from(i).unwrap_or(u32::MAX)));
            rows.push(JobRow {
                seq: 0,
                job_id: id.clone(),
                kind: spec.kind.to_string(),
                lane: spec.lane,
                priority: spec.priority,
                module: spec.module.clone(),
                args: spec.args.clone(),
                project: spec.project.clone(),
                asset_id: spec.asset_id.clone(),
                doc_id: spec.doc_id.clone(),
                status: JobStatus::Queued,
                substatus: Some(Substatus::Waiting),
                attempt: 1,
                created_utc: now,
                updated_utc: now,
                started_utc: None,
                finished_utc: None,
                watchdog: None,
                vram_unchecked: false,
                error: None,
                result: None,
                retry_of: retry_of.clone(),
                trace_id: trace_id.clone(),
                idem_scope: idem_scope.clone(),
                idem_key,
                args_hash: hash,
                expected_secs: spec.expected_secs,
                expected_output_bytes: spec.expected_output_bytes,
                vram_need_mib: spec.vram_need_mib,
                engine: spec.engine,
                group: spec.group.clone(),
                external_side_effects: spec.external_side_effects,
                reservation: reservation.clone(),
                origin: origin.clone(),
                external_id: None,
                batch_id: batch_id.clone(),
                batch_index,
                order_key: keys[i],
                started_by: started_by.clone(),
                status_seq: Vec::new(),
                report: RunReport::default(),
                withdrawn_id,
                estimate: estimate.clone(),
                estimate_key,
            });
            let writer = self
                .job_writer(scope, started_by.as_ref(), retry_of.as_deref())
                .await;
            infos.push(Info {
                id: JobId(id),
                spec,
                scope: scope.clone(),
                trace_id,
                reservation,
                retry_of,
                origin,
                idem_scope,
                started_by,
                writer,
                batch: (batch_id, batch_index),
                windows: Arc::default(),
                wall: estimate.and_then(|e| e.wall_s),
                queued_by: event_span::current().map(|s| s.id().to_string()),
                created_utc: now,
            });
        }
        // Each job's lock is held from its insert to its first announcement.
        let locks: Vec<_> = infos.iter().map(|i| self.job_lock(i.id.as_str())).collect();
        let mut guards = Vec::with_capacity(locks.len());
        for l in &locks {
            guards.push(l.lock().await);
        }
        let forget = |me: &Self| {
            let mut held = lock(&me.locks);
            for info in &infos {
                held.remove(info.id.as_str());
            }
        };
        let inserted = match record::insert_batch(scope.db(), rows).await {
            Err(e) => {
                drop(guards);
                forget(self);
                return Err(state_unavailable(&e, trace_id));
            }
            Ok(Inserted::Existing(existing)) => {
                drop(guards);
                forget(self);
                if existing.first().is_some_and(|e| e.args_hash != first_hash) {
                    return Err(ErrorBody::new(
                        &codes::IDEMPOTENCY_CONFLICT,
                        "The idempotency key was used before for another job.",
                        trace_id,
                    ));
                }
                if let Some(rv) = &reservation {
                    tracing::info!(job_id = ?existing.first().map(|e| &e.job_id), reservation = %rv, "the key's job exists; the call's own reservation is released");
                    self.reservations().release(rv, &owner).await;
                }
                return Ok(existing);
            }
            Ok(Inserted::Retried(by)) => {
                drop(guards);
                forget(self);
                return Err(ErrorBody::new(
                    &codes::JOB_NOT_RETRYABLE,
                    format!("The job was already retried as {by}; retry that job instead."),
                    trace_id,
                ));
            }
            Ok(Inserted::New(rows)) => rows,
        };
        for row in &inserted {
            self.announce(scope.workspace(), row).await;
        }
        if let (Some(rv), Some(info)) = (&reservation, infos.first()) {
            self.reservations().hand_over(rv, &owner, &info.id).await;
        }
        drop(guards);
        for (info, row) in infos.into_iter().zip(&inserted) {
            self.enqueue(info, true, row.order_key);
        }
        Ok(inserted)
    }

    /// Each new job's estimate key (its handler's, from its arguments) and the estimate it
    /// takes at submission (CORE-161, P4a-R40), asked once per kind and key; no estimate
    /// without an estimator.
    async fn estimates(&self, news: &[NewJob]) -> Vec<(Option<String>, Option<Estimate>)> {
        let estimator = read(&self.estimator);
        let mut asked: HashMap<(&str, Option<String>), Estimate> = HashMap::new();
        let mut out = Vec::with_capacity(news.len());
        for new in news {
            let kind = new.spec.kind;
            let key = self
                .handler(kind)
                .and_then(|h| h.estimate_key(&new.spec.args));
            let estimate = match &estimator {
                None => None,
                Some(e) => Some(match asked.get(&(kind, key.clone())) {
                    Some(known) => known.clone(),
                    None => {
                        let fresh = e.estimate(kind, key.as_deref()).await;
                        asked.insert((kind, key.clone()), fresh.clone());
                        fresh
                    }
                }),
            };
            out.push((key, estimate));
        }
        out
    }

    /// One new job row ([`Shared::submit_many`]).
    async fn submit_new(self: &Arc<Self>, scope: &Scope, new: NewJob) -> Result<JobRow, ErrorBody> {
        let mut rows = self.submit_many(scope, vec![new]).await?;
        Ok(rows.remove(0))
    }

    /// The next `n` core-wide submission keys (CORE-160; Appendix G "Queue order"): one
    /// counter for every scope's `state.db`, above every key this core queued and never below
    /// the time in microseconds, so first in, first out holds across scopes and restarts. Its
    /// high-water mark is kept in the suite `state.db` (read at the first submission of a
    /// run, raised with each), so a clock set back across a restart never gives a newer job
    /// a lower key. A mark that can't be read or written is logged; the keys still come.
    async fn order_keys(&self, n: usize) -> Vec<i64> {
        self.order_seeded
            .get_or_init(|| async {
                match record::order_mark(self.states.suite()).await {
                    Ok(Some(mark)) => {
                        let mut q = self.queue();
                        q.last_order = q.last_order.max(mark);
                    }
                    Ok(None) => {}
                    Err(e) => {
                        tracing::info!(error = %e, "the order counter's mark can't be read");
                    }
                }
            })
            .await;
        let keys = self.next_keys(n);
        if let Some(last) = keys.last() {
            self.keep_order_mark(*last).await;
        }
        keys
    }

    /// Writes `key` as the order counter's high-water mark (logged when it can't be).
    async fn keep_order_mark(&self, key: i64) {
        if let Err(e) = record::raise_order_mark(self.states.suite(), key).await {
            tracing::info!(error = %e, "the order counter's mark can't be written");
        }
    }

    /// The next `n` keys of the counter, in memory ([`Shared::order_keys`]).
    fn next_keys(&self, n: usize) -> Vec<i64> {
        let floor = self
            .clock
            .utc_now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX));
        let mut q = self.queue();
        (0..n)
            .map(|_| {
                q.last_order = q.last_order.saturating_add(1).max(floor);
                q.last_order
            })
            .collect()
    }

    /// A new queue entry for `info`'s job, with its class place `order_key`.
    fn active(info: Info, order_key: i64) -> Active {
        Active {
            waiting_since_utc: info.created_utc,
            restart_held_since_utc: None,
            info,
            order_key,
            restart_held: false,
            held_shown: false,
            reasons_shown: Vec::new(),
            substatus: Some(Substatus::Waiting),
            withdrawal: Withdrawal::None,
            report: RunReport::default(),
            last_progress: None,
            unresponsive: false,
            head: false,
            overtaken: 0,
            running: false,
            completing: false,
            recording: false,
            cancel: watch::Sender::new(false),
            cancelling: false,
            preempted: false,
            engine_cancel_sent: false,
            ctx: None,
            progress: None,
            waiting_for_vram: false,
            exec_start: None,
            slow: false,
            span: None,
        }
    }

    /// Adds `info`'s job to the queue (with the CORE-125 preemption when `preempt` allows it)
    /// and starts what can start. After the shutdown step nothing is added: the row stays
    /// queued, and the next start recovers it. `false` then.
    fn enqueue(self: &Arc<Self>, info: Info, preempt: bool, order_key: i64) -> bool {
        let id = info.id.to_string();
        let preempt = {
            let mut q = self.queue();
            if q.closed {
                // The shutdown step has run: the row stays queued, and the next start
                // recovers it as interrupted (and releases its reservation).
                lock(&self.locks).remove(&id);
                return false;
            }
            let preempt = if preempt {
                self.preemption(&mut q, &info.spec)
            } else {
                None
            };
            q.last_order = q.last_order.max(order_key);
            q.jobs.insert(id, Shared::active(info, order_key));
            preempt
        };
        if let Some((ctx, handler)) = preempt {
            tokio::spawn(async move { handler.cancel_in_engine(&ctx).await });
        }
        self.pump();
        true
    }

    /// Adds a job a restart holds (P4a-R41) to the queue, with its row's place and report: it
    /// shows `queue_paused` and starts only once a resume releases it. `false` after the
    /// shutdown step.
    fn enqueue_held(self: &Arc<Self>, info: Info, row: &JobRow) -> bool {
        let id = info.id.to_string();
        let mut q = self.queue();
        if q.closed {
            return false;
        }
        let mut a = Shared::active(info, row.order_key);
        a.restart_held = true;
        // Held since its row was written `queue_paused`: earlier, by an earlier core's
        // pause, or now, by this hold (`Shared::hold`).
        a.restart_held_since_utc = Some(row.paused_utc().unwrap_or_else(|| self.now()));
        a.held_shown = true;
        a.reasons_shown = vec![RESTART_REASON.to_string()];
        a.substatus = row.substatus;
        a.report = row.report.clone();
        q.last_order = q.last_order.max(row.order_key);
        q.jobs.insert(id, a);
        true
    }

    /// CORE-125: with `preempt_agent_batches`, an `interactive` job cancels the running
    /// `agent` engine job of its lane; that job goes back to the head of its class when its
    /// run ends. A `user` job is never touched, nor a job with external side effects (it is
    /// never re-run automatically, CORE-128, ARCH-022). Returns the engine cancel to run.
    fn preemption(
        &self,
        q: &mut Queue,
        incoming: &JobSpec,
    ) -> Option<(Arc<JobCtx>, Arc<dyn JobHandler>)> {
        if !self.preempt.load(Ordering::SeqCst) || incoming.priority != Priority::Interactive {
            return None;
        }
        let running = q.lanes[incoming.lane.index()].running.clone()?;
        let a = q.jobs.get_mut(&running)?;
        if a.info.spec.priority != Priority::Agent
            || a.info.spec.engine.is_none()
            || a.info.spec.external_side_effects
            || a.cancelling
            || a.preempted
            || a.completing
        {
            return None;
        }
        tracing::info!(job_id = %running, "an interactive job preempts a running agent job");
        a.preempted = true;
        a.cancel.send_replace(true);
        if a.engine_cancel_sent {
            return None;
        }
        let ctx = a.ctx.clone()?;
        a.engine_cancel_sent = true;
        Some((ctx, self.handler(a.info.spec.kind)?))
    }

    /// Starts the next job of each free lane (CORE-121, CORE-123, CORE-124); none while the
    /// core drains. A queued job a lane's pause or a restart holds is never picked (the pause
    /// is decided before the admission, so before VRAM; CORE-160) and shows `queue_paused`
    /// with its reasons; one released shows `waiting` again.
    fn pump(self: &Arc<Self>) {
        if self.draining() {
            return;
        }
        let admission = read(&self.admission);
        let mut start = Vec::new();
        let mut wait = Vec::new();
        let mut rewait = Vec::new();
        let mut held = Vec::new();
        let mut released = Vec::new();
        let mut reasons_changed = Vec::new();
        {
            let mut q = self.queue();
            if q.closed {
                return;
            }
            // What each queued job shows: held by a reason, or waiting its turn.
            let Queue { jobs, lanes, .. } = &mut *q;
            for (id, a) in jobs.iter_mut() {
                if a.running || a.completing {
                    continue;
                }
                let reasons = a.hold_reasons(&lanes[a.info.spec.lane.index()]);
                let holding = !reasons.is_empty();
                if holding && !a.held_shown {
                    a.held_shown = true;
                    a.waiting_for_vram = false;
                    held.push((id.clone(), a.info.scope.clone()));
                } else if !holding && a.held_shown {
                    a.held_shown = false;
                    released.push((id.clone(), a.info.scope.clone()));
                } else if holding && reasons != a.reasons_shown {
                    reasons_changed.push((id.clone(), a.info.scope.clone()));
                }
                a.reasons_shown = reasons;
            }
            for lane in Lane::ALL {
                let li = lane.index();
                if q.lanes[li].running.is_some() {
                    continue;
                }
                let picked = {
                    let candidates: Vec<Candidate<'_>> = q
                        .jobs
                        .iter()
                        .filter(|(_, a)| {
                            !a.running && !a.completing && !a.held_shown && a.info.spec.lane == lane
                        })
                        .map(|(id, a)| Candidate {
                            id,
                            priority: a.info.spec.priority,
                            head: a.head,
                            order: a.order_key,
                            group: a.info.spec.group.as_deref(),
                            overtaken: a.overtaken,
                        })
                        .collect();
                    queue::pick(&candidates, q.lanes[li].group.as_deref()).map(|p| {
                        let overtakes: Vec<String> =
                            p.overtakes.iter().map(|o| (*o).to_string()).collect();
                        (p.id.to_string(), overtakes)
                    })
                };
                let Some((id, overtakes)) = picked else {
                    continue;
                };
                // A job that waited for VRAM but is no longer the lane's pick waits for its
                // turn again (`waiting`).
                for (other, a) in &mut q.jobs {
                    if a.waiting_for_vram && a.info.spec.lane == lane && *other != id {
                        a.waiting_for_vram = false;
                        rewait.push((other.clone(), a.info.scope.clone()));
                    }
                }
                let a = q.jobs.get_mut(&id).expect("a picked job is queued");
                match admission.admit(&a.info.spec) {
                    Admit::Wait => {
                        // It waits for its engine, not for VRAM: `waiting` again.
                        if a.waiting_for_vram {
                            a.waiting_for_vram = false;
                            rewait.push((id, a.info.scope.clone()));
                        }
                    }
                    Admit::WaitForVram { need_mib, free_mib } => {
                        if !a.waiting_for_vram {
                            a.waiting_for_vram = true;
                            tracing::info!(job_id = %id, need_mib, free_mib, "a job waits for VRAM");
                            wait.push((id, a.info.scope.clone()));
                        }
                    }
                    admit => {
                        a.running = true;
                        a.head = false;
                        a.waiting_for_vram = false;
                        let group = a.info.spec.group.clone();
                        for o in overtakes {
                            if let Some(o) = q.jobs.get_mut(&o) {
                                o.overtaken += 1;
                            }
                        }
                        let lane_state = &mut q.lanes[li];
                        lane_state.running = Some(id.clone());
                        lane_state.group = group;
                        start.push((id, admit == Admit::GoUnchecked));
                    }
                }
            }
            self.tell_busy(&mut q);
        }
        self.publish_queues();
        for (id, scope) in held {
            let shared = self.clone();
            tokio::spawn(event_span::in_current(async move {
                // Only while it is still held and not shown so already.
                let still_held: Guard = |a| {
                    a.held_shown
                        && !a.running
                        && !a.completing
                        && a.substatus != Some(Substatus::QueuePaused)
                };
                shared
                    .apply(
                        &id,
                        &scope,
                        Change::to(Substatus::QueuePaused),
                        Some(still_held),
                    )
                    .await;
            }));
        }
        for (id, scope) in released {
            let shared = self.clone();
            tokio::spawn(event_span::in_current(async move {
                // Only while it is still released, not picked since, and shown held.
                let still_released: Guard = |a| {
                    !a.held_shown
                        && !a.running
                        && !a.completing
                        && !a.waiting_for_vram
                        && a.substatus == Some(Substatus::QueuePaused)
                };
                shared
                    .apply(
                        &id,
                        &scope,
                        Change::to(Substatus::Waiting),
                        Some(still_released),
                    )
                    .await;
            }));
        }
        for (id, scope) in reasons_changed {
            let shared = self.clone();
            tokio::spawn(event_span::in_current(async move {
                shared.announce_live(&id, &scope).await;
            }));
        }
        for (id, scope) in wait {
            let shared = self.clone();
            tokio::spawn(event_span::in_current(async move {
                // Only while it still waits: a job admitted meanwhile is `submitting` already.
                let still_waiting: Guard = |a| a.waiting_for_vram && !a.running && !a.completing;
                shared
                    .apply(
                        &id,
                        &scope,
                        Change::to(Substatus::WaitingForVram),
                        Some(still_waiting),
                    )
                    .await;
            }));
        }
        for (id, scope) in rewait {
            let shared = self.clone();
            tokio::spawn(event_span::in_current(async move {
                // Only while it still waits for its turn: not picked and waiting again since,
                // and not held meanwhile.
                let overtaken: Guard =
                    |a| !a.waiting_for_vram && !a.running && !a.completing && !a.held_shown;
                shared
                    .apply(&id, &scope, Change::to(Substatus::Waiting), Some(overtaken))
                    .await;
            }));
        }
        for (id, unchecked) in start {
            let shared = self.clone();
            tokio::spawn(async move { shared.run_job(id, unchecked).await });
        }
    }

    /// The disk preflight (CORE-128): `store.disk_full` when the staging volume has less
    /// than 2 × the expected output + 64 MiB free. A volume that can't be read is logged and
    /// passes.
    async fn preflight(&self, info: &Info) -> Option<ErrorBody> {
        let root: PathBuf = match &info.scope {
            Scope::Workspace(open) => open.store.root().to_path_buf(),
            Scope::Suite(_) => self.hub.env().local_dir(),
        };
        let need = info
            .spec
            .expected_output_bytes
            .saturating_mul(2)
            .saturating_add(DISK_MARGIN_BYTES);
        let shown = root.display().to_string();
        let free = tokio::task::spawn_blocking(move || lil_platform::volume::free_bytes(&root))
            .await
            .map_err(|e| std::io::Error::other(e.to_string()))
            .and_then(|r| r);
        match free {
            Ok(free) if free < need => {
                let mut error = ErrorBody::new(
                    &codes::STORE_DISK_FULL,
                    format!(
                        "The job needs {need} bytes free on its volume, and it has {free}. Free some space and retry. The folder: {shown}"
                    ),
                    &info.trace_id,
                );
                error.data = Some(json!({"need_bytes": need, "free_bytes": free}));
                Some(error)
            }
            Ok(_) => None,
            Err(e) => {
                tracing::info!(job_id = %info.id, error = %e, "the free space for a job can't be read; it runs");
                None
            }
        }
    }

    fn ctx_for(
        self: &Arc<Self>,
        info: &Info,
        attempt: u32,
        cancel: watch::Receiver<bool>,
    ) -> JobCtx {
        JobCtx {
            id: info.id.clone(),
            spec: info.spec.clone(),
            attempt,
            trace_id: info.trace_id.clone(),
            workspace: info.scope.workspace().cloned(),
            events: self.events.clone(),
            cancel,
            state: info.scope.db_arc(),
            reservation: info.reservation.clone(),
            windows: info.windows.clone(),
            jobs: self.clone(),
            writer: info.writer,
        }
    }

    /// `(cancelling, preempted, withdrawn)` of a job this core runs.
    pub(super) fn flags(&self, id: &str) -> (bool, bool, bool) {
        self.queue().jobs.get(id).map_or((true, false, false), |a| {
            (
                a.cancelling,
                a.preempted,
                a.withdrawal == Withdrawal::Withdrawn,
            )
        })
    }

    /// One job's run, from its start to its end (module docs of [`crate::jobs`]).
    async fn run_job(self: Arc<Self>, id: String, unchecked: bool) {
        let Some((info, mut cancel)) = self
            .queue()
            .jobs
            .get(&id)
            .map(|a| (a.info.clone(), a.cancel.subscribe()))
        else {
            return;
        };
        let span = tracing::info_span!("job", job_id = %id, trace_id = %info.trace_id);
        // Its event span (QA-107, PDF-R5): a `consumer` linked to the call that queued it.
        let job = self
            .events
            .open_span(SpanKind::Consumer, info.queued_by.iter().cloned().collect());
        if let Some(a) = self.queue().jobs.get_mut(&id) {
            a.span = Some(job.clone());
        }
        let events = self.events.clone();
        let body = async move {
            let Some(handler) = self.handler(info.spec.kind) else {
                let error = ErrorBody::new(&codes::CORE_BUG, "The job's handler is gone.", &info.trace_id);
                return self.complete(&info, 1, End::Failed(error)).await;
            };
            let first = record::get(info.scope.db(), &id).await.ok().flatten();
            let mut attempt = first.map_or(1, |r| r.attempt.max(1));
            if let Some(error) = self.preflight(&info).await {
                return self.complete(&info, attempt, End::Failed(error)).await;
            }
            let mut announced = false;
            loop {
                // The watchdog and the stall rule measure each attempt from its own start.
                if let Some(a) = self.queue().jobs.get_mut(&id) {
                    a.exec_start = None;
                    a.last_progress = None;
                    a.unresponsive = false;
                }
                let initial = if info.spec.engine.is_some() {
                    Substatus::Submitting
                } else {
                    Substatus::Executing
                };
                let mut c = Change::to(initial);
                c.attempt = Some(attempt);
                c.started_utc = Some(self.now());
                // Only ever set: a job that ran unchecked once (a run before a preemption) stays
                // marked.
                if unchecked {
                    c.vram_unchecked = Some(true);
                }
                // CORE-120: the attempt's state (`submitting` for an engine job) is persisted
                // before the handler runs; a job being cancelled keeps `cancelling`.
                let live: Guard = |a| !a.cancelling && !a.preempted;
                match self.apply_checked(&id, &info.scope, c, Some(live)).await {
                    Ok(Some(_)) => {}
                    Ok(None) => {
                        let (cancelling, preempted, withdrawn) = self.flags(&id);
                        if cancelling {
                            return self.complete(&info, attempt, End::Cancelled).await;
                        }
                        if withdrawn {
                            return self.requeue_withdrawn(&info, attempt).await;
                        }
                        if preempted {
                            return self.requeue(&info).await;
                        }
                        tracing::info!("a job's row is final or gone before its attempt; it doesn't run");
                        self.leave(&info);
                        return self.pump();
                    }
                    Err(e) => {
                        let error = state_unavailable(&e, &info.trace_id);
                        return self.fail_unstarted(&info, error).await;
                    }
                }
                let ctx = Arc::new(self.ctx_for(&info, attempt, cancel.clone()));
                let proceed = {
                    let mut q = self.queue();
                    match q.jobs.get_mut(&id) {
                        Some(a) if !a.cancelling && !a.preempted => {
                            a.ctx = Some(ctx.clone());
                            true
                        }
                        _ => false,
                    }
                };
                if proceed && !announced {
                    announced = true;
                    self.run_started(&ctx).await;
                }
                let result = if proceed {
                    let (h, c) = (handler.clone(), ctx.clone());
                    let run = tokio::spawn(event_span::in_current(
                        async move { h.run(&c).await }.in_current_span(),
                    ));
                    match run.await {
                        Ok(result) => result,
                        Err(e) => {
                            tracing::error!(answered = true, error = %e, "a job handler panicked");
                            Err(JobFailure::Final(ErrorBody::new(
                                &codes::CORE_BUG,
                                format!("The {} job failed with an internal error. This is a bug in LILITH.", info.spec.kind),
                                &info.trace_id,
                            )))
                        }
                    }
                } else {
                    Err(JobFailure::Final(cancelled_error(&info.trace_id)))
                };
                if let Some(a) = self.queue().jobs.get_mut(&id) {
                    a.ctx = None;
                    // The attempt is over: neither its backoff nor its end counts (watchdog).
                    a.exec_start = None;
                }
                let (cancelling, preempted, withdrawn) = self.flags(&id);
                // An unknown outcome stays unknown, and an engine that lost the job is an
                // interruption, whatever cancel or preemption came meanwhile: a cancel never
                // hides a charge that may have happened, the outputs salvaged are kept, and
                // neither is ever requeued (nor re-run, when it was being cancelled).
                let failure = match result {
                    Ok(done) => return self.complete(&info, attempt, End::Succeeded(done)).await,
                    Err(JobFailure::Unknown(error)) => {
                        return self.complete(&info, attempt, End::Unknown(error)).await;
                    }
                    Err(JobFailure::Interrupted { error, salvaged }) => {
                        return self.complete(&info, attempt, End::Interrupted { error, salvaged }).await;
                    }
                    Err(_) if cancelling => return self.complete(&info, attempt, End::Cancelled).await,
                    // Its pending prompt was withdrawn by a pause (CORE-160): it waits again.
                    Err(_) if withdrawn => return self.requeue_withdrawn(&info, attempt).await,
                    Err(_) if preempted => return self.requeue(&info).await,
                    Err(failure) => failure,
                };
                let end = match failure {
                    JobFailure::Retryable(error) if attempt < MAX_ATTEMPTS => {
                        let mut c = Change::to(Substatus::Retrying {
                            attempt,
                            of: MAX_ATTEMPTS,
                        });
                        c.error = Some(Some(error));
                        self.apply(&id, &info.scope, c, Some(live)).await;
                        self.events.publish(
                            &format!("job:{id}"),
                            json!({"kind": "retrying", "attempt": attempt, "of": MAX_ATTEMPTS}),
                        );
                        let woke = tokio::select! {
                            () = tokio::time::sleep(backoff(attempt)) => false,
                            _ = cancel.wait_for(|c| *c) => true,
                        };
                        if woke {
                            let (cancelling, preempted, _) = self.flags(&id);
                            if preempted && !cancelling {
                                return self.requeue(&info).await;
                            }
                            return self.complete(&info, attempt, End::Cancelled).await;
                        }
                        // A pause that came during the backoff holds the next attempt
                        // (CORE-160): it waits again, and runs as that attempt once released.
                        if self.hold_if_paused(&id, Some(attempt + 1), false).await {
                            return self.requeue_withdrawn(&info, attempt + 1).await;
                        }
                        attempt += 1;
                        continue;
                    }
                    JobFailure::Retryable(error) | JobFailure::Final(error) => End::Failed(error),
                    JobFailure::Interrupted { error, salvaged } => End::Interrupted { error, salvaged },
                    JobFailure::Unknown(error) => End::Unknown(error),
                };
                return self.complete(&info, attempt, end).await;
            }
        }
        .instrument(span);
        job.clone().scope(body).await;
        events.end_span(&job);
    }

    /// A job whose attempt couldn't be persisted (CORE-120): its handler never ran. It is written
    /// `failed` with `error`, and only once that write is in do its completions run (with a
    /// [`super::never_started`] outcome); when the database refuses that too, the row is left for
    /// the next start's recovery, which runs them.
    async fn fail_unstarted(self: &Arc<Self>, info: &Info, error: ErrorBody) {
        if let Some(a) = self.queue().jobs.get_mut(info.id.as_str()) {
            a.completing = true;
        }
        self.tell_end(&info.id);
        let mut c = Change::finished(JobStatus::Failed);
        let how = retry_of_end(
            info.origin.is_some(),
            info.spec.external_side_effects,
            false,
        );
        c.error = Some(Some(job_error(error, info.id.as_str(), how)));
        c.finished_utc = Some(self.now());
        if let Some(row) = self.apply(info.id.as_str(), &info.scope, c, None).await
            && let Some(ctx) = self.ctx_from_row(&row, &info.scope).await
        {
            self.run_completions(&ctx, &not_started(&info.trace_id), None)
                .await;
        }
        self.leave(info);
        self.pump();
    }

    /// A preempted job goes back to the head of its class (CORE-125); its attempt stays.
    async fn requeue(self: &Arc<Self>, info: &Info) {
        self.apply(
            info.id.as_str(),
            &info.scope,
            Change::to(Substatus::Waiting),
            None,
        )
        .await;
        {
            let mut q = self.queue();
            let lane = info.spec.lane.index();
            if q.lanes[lane].running.as_deref() == Some(info.id.as_str()) {
                q.lanes[lane].running = None;
            }
            if let Some(a) = q.jobs.get_mut(info.id.as_str()) {
                a.running = false;
                a.waiting_since_utc = self.now();
                a.head = true;
                a.preempted = false;
                a.engine_cancel_sent = false;
                a.exec_start = None;
                a.cancel = watch::Sender::new(false);
            }
            self.tell_busy(&mut q);
        }
        self.pump();
    }

    /// A job whose pending prompt a pause withdrew (CORE-160), or that a pause held before it
    /// reached its engine ([`Shared::hold_if_paused`]), leaves its lane and waits again: its
    /// row was written (`queue_paused`; a withdrawn prompt's id moved to `withdrawn_id`), and
    /// its next attempt posts a new prompt only once an old one is gone (CORE-120). A job
    /// cancelled meanwhile (a `job.cancel` while the hold was written) ends `cancelled` now, as
    /// attempt `attempt`, instead of waiting held.
    async fn requeue_withdrawn(self: &Arc<Self>, info: &Info, attempt: u32) {
        let cancelling = {
            let mut q = self.queue();
            let cancelling = q.jobs.get(info.id.as_str()).is_some_and(|a| a.cancelling);
            if !cancelling {
                Self::leave_lane_queued(&mut q, info, self.now());
                self.tell_busy(&mut q);
            }
            cancelling
        };
        if cancelling {
            return self.complete(info, attempt, End::Cancelled).await;
        }
        tracing::info!(job_id = %info.id, "a job whose prompt was withdrawn waits again");
        self.pump();
    }

    /// [`Shared::requeue_withdrawn`]'s change to the queue: the job leaves its lane and waits.
    fn leave_lane_queued(q: &mut Queue, info: &Info, now: i64) {
        let lane = info.spec.lane.index();
        if q.lanes[lane].running.as_deref() == Some(info.id.as_str()) {
            q.lanes[lane].running = None;
        }
        if let Some(a) = q.jobs.get_mut(info.id.as_str()) {
            a.running = false;
            a.waiting_since_utc = now;
            a.withdrawal = Withdrawal::None;
            a.engine_cancel_sent = false;
            a.exec_start = None;
            a.cancel = watch::Sender::new(false);
        }
    }

    /// Whether the job is still in its completions in this core: the shutdown step gives up on
    /// a job that took longer than [`COMPLETION_GRACE`], and then nothing more is written.
    fn still_completing(&self, id: &str) -> bool {
        self.queue().jobs.get(id).is_some_and(|a| a.completing)
    }

    /// A job ends: a job that worked is written `ingesting` with its result first (module
    /// docs, "Crash windows"); then its completions in registration order (none for
    /// `interrupted_unknown`), then the Record step of a job that worked, then its final
    /// state; it leaves the queue and the lane's next job starts. A job that ends after the
    /// shutdown step records nothing.
    async fn complete(self: &Arc<Self>, info: &Info, attempt: u32, end: End) {
        {
            let mut q = self.queue();
            // A job whose end began before the shutdown step (a queued job being cancelled)
            // still ends: the step waits for it.
            let begun = q.jobs.get(info.id.as_str()).is_some_and(|a| a.completing);
            if q.closed && !begun {
                tracing::info!(job_id = %info.id, "a job ended after the shutdown step; its end is not recorded");
                return;
            }
            if let Some(a) = q.jobs.get_mut(info.id.as_str()) {
                a.completing = true;
            }
        }
        let id = info.id.as_str();
        // The run's span, when it ends in its own run (a `consumer` span, run_job's), takes
        // the end's status; a queued job cancelled by a call leaves the call's span alone.
        if let Some(run) = event_span::current().filter(|s| s.kind() == SpanKind::Consumer) {
            run.set_status(match end {
                End::Succeeded(_) => SpanStatus::Ok,
                End::Cancelled => SpanStatus::Unset,
                End::Failed(_) | End::Interrupted { .. } | End::Unknown(_) => SpanStatus::Error,
            });
        }
        self.tell_end(&info.id);
        // CORE-128, ARCH-022: only local work is re-run automatically, and never while the
        // core drains. The re-run takes the reservation over.
        // A job you were cancelling when its engine lost it is not run again.
        let rerun = matches!(end, End::Interrupted { .. })
            && !self.flags(id).0
            && info.spec.priority == Priority::Agent
            && info.retry_of.is_none()
            && !info.spec.external_side_effects
            && !self.draining();
        if let End::Succeeded(done) = &end {
            lock(&info.windows).extend(done.windows.iter().cloned());
            let mut c = Change::to(Substatus::Ingesting);
            c.result = Some(JobResult {
                structured: done.structured.clone(),
                artifacts: done.artifacts.clone(),
                structured_truncated: false,
                artifacts_truncated: false,
            });
            self.apply(id, &info.scope, c, None).await;
        }
        let mut ctx = self.ctx_for(info, attempt, watch::Sender::new(false).subscribe());
        if rerun {
            ctx.reservation = None;
        }
        let all_cached = {
            let mut q = self.queue();
            q.jobs.get_mut(id).is_some_and(|a| {
                // Nothing executes any more.
                a.report.indeterminate = false;
                a.report.all_cached
            })
        };
        let outcome = match &end {
            End::Succeeded(done) => Outcome::Ok(ToolOutput {
                structured: done.structured.clone(),
                artifacts: done.artifacts.clone(),
                summary_text: if all_cached {
                    NOTHING_CHANGED.to_string()
                } else {
                    format!("{} succeeded", info.spec.kind)
                },
            }),
            End::Failed(error) | End::Interrupted { error, .. } | End::Unknown(error) => {
                Outcome::Error {
                    error: error.clone(),
                }
            }
            End::Cancelled => Outcome::Error {
                error: cancelled_error(&info.trace_id),
            },
        };
        if matches!(end, End::Unknown(_)) {
            lock(&self.unknown_windows).insert(id.to_string(), info.windows.clone());
        } else {
            let done = match &end {
                End::Succeeded(done) => Some(done),
                _ => None,
            };
            self.run_completions(&ctx, &outcome, done).await;
        }
        if !self.still_completing(id) {
            tracing::info!(
                job_id = id,
                "the shutdown step marked the job interrupted during its completions; its end is not recorded"
            );
            return;
        }
        let now = self.now();
        let c = match end {
            End::Succeeded(done) => match self.recorded(info, &ctx, done, now).await {
                Some(c) => c,
                None => {
                    tracing::info!(
                        job_id = id,
                        "the shutdown step marked the job interrupted before its Record step; its end is not recorded"
                    );
                    return;
                }
            },
            End::Failed(error) => {
                let mut c = Change::finished(JobStatus::Failed);
                let how = retry_of_end(
                    info.origin.is_some(),
                    info.spec.external_side_effects,
                    false,
                );
                c.error = Some(Some(job_error(error, id, how)));
                c.finished_utc = Some(now);
                c
            }
            End::Cancelled => {
                let mut c = Change::finished(JobStatus::Cancelled);
                c.error = Some(None);
                c.finished_utc = Some(now);
                c
            }
            End::Interrupted { error, salvaged } => {
                let mut c = Change::to(Substatus::Interrupted);
                let how = if rerun {
                    RetryHow::Rerun
                } else {
                    retry_of_end(info.origin.is_some(), info.spec.external_side_effects, true)
                };
                c.error = Some(Some(job_error(error, id, how)));
                c.result = Some(JobResult {
                    structured: json!({}),
                    artifacts: salvaged,
                    structured_truncated: false,
                    artifacts_truncated: false,
                });
                c.finished_utc = Some(now);
                c
            }
            End::Unknown(error) => {
                // QA-007: `after_resolve`; it is retried by no one until you resolve it.
                let mut c = Change::to(Substatus::InterruptedUnknown);
                c.error = Some(Some(job_error(error, id, RetryHow::Resolve)));
                c
            }
        };
        let ended = self.apply(id, &info.scope, c, None).await;
        if ended.is_some_and(|row| row.status == JobStatus::Succeeded) {
            for c in read(&self.completions) {
                c.succeeded(&ctx).await;
            }
        }
        self.leave(info);
        if rerun {
            tracing::info!(
                job_id = id,
                "an interrupted agent job runs once more as a new job"
            );
            let new = NewJob {
                spec: info.spec.clone(),
                trace_id: info.trace_id.clone(),
                idem: None,
                caller_scope: info.idem_scope.clone(),
                reservation: info.reservation.clone(),
                owner: id.to_string(),
                retry_of: Some(id.to_string()),
                origin: info.origin.clone(),
                started_by: info.started_by.clone(),
                batch: Some(info.batch.clone()),
            };
            if let Err(e) = self.submit_new(&info.scope, new).await {
                tracing::info!(job_id = id, code = %e.code, "the re-run of an interrupted agent job could not be queued");
                if let Some(rv) = &info.reservation {
                    self.reservations().release(rv, id).await;
                }
            }
        }
        self.pump();
    }

    /// The final change of a job that worked: its Record step first (CORE-015 step 9), whose
    /// hand-off block and warnings go into the result, as the inline Record stage does. A
    /// Record step that fails before the manifest edit fails the job, and the completions, which
    /// ran for a job that worked, are told ([`JobCompletion::record_failed`]). `None`: the shutdown
    /// step gave up on the job before its Record step began, so nothing is recorded.
    async fn recorded(
        &self,
        info: &Info,
        ctx: &JobCtx,
        mut done: JobDone,
        now: i64,
    ) -> Option<Change> {
        let mut structured = std::mem::take(&mut done.structured);
        if let Some(mut plan) = done.record.take() {
            // The job's writer, whatever the handler put in the plan: a handler never writes
            // for anyone but the caller that submitted the job (CORE-040).
            plan.writer = info.writer;
            // Claimed under the queue's lock: from here on the shutdown step leaves the job to
            // write its own final state, so the row agrees with the recorded run.
            {
                let mut q = self.queue();
                match q.jobs.get_mut(info.id.as_str()) {
                    Some(a) if a.completing => a.recording = true,
                    _ => return None,
                }
            }
            let recorded = match info.scope.workspace() {
                None => Err(ErrorBody::new(
                    &codes::CORE_BUG,
                    format!(
                        "The {} job left a record without a workspace. This is a bug in LILITH.",
                        info.spec.kind
                    ),
                    &info.trace_id,
                )),
                Some(open) => {
                    let today = lil_schema::time::date(open.store.now_utc());
                    apply_record(
                        &open.store,
                        &open.index,
                        &self.events,
                        &open.ws.id,
                        &today,
                        plan,
                    )
                    .await
                    .map_err(|e| e.to_error(&info.trace_id))
                }
            };
            match recorded {
                Ok(recorded) => {
                    if let Value::Object(map) = &mut structured {
                        map.insert(
                            "handoff".into(),
                            serde_json::to_value(&recorded.handoff)
                                .expect("a hand-off block serialises"),
                        );
                        crate::pipeline::merge_warnings(map, recorded.warnings);
                    }
                }
                Err(mut error) => {
                    tracing::warn!(job_id = %info.id, code = %error.code, "a job's Record step failed");
                    if let Some(open) = info.scope.workspace() {
                        kept::say_where(&open.store, done.folders, &mut error).await;
                    }
                    if let Some(run) =
                        event_span::current().filter(|s| s.kind() == SpanKind::Consumer)
                    {
                        run.set_status(SpanStatus::Error);
                    }
                    let how = retry_of_end(
                        info.origin.is_some(),
                        info.spec.external_side_effects,
                        false,
                    );
                    let error = job_error(error, info.id.as_str(), how);
                    for c in read(&self.completions) {
                        c.record_failed(ctx, &error).await;
                    }
                    let mut c = Change::finished(JobStatus::Failed);
                    c.error = Some(Some(error));
                    c.finished_utc = Some(now);
                    return Some(c);
                }
            }
        }
        let mut c = Change::finished(JobStatus::Succeeded);
        c.error = Some(None);
        c.result = Some(JobResult {
            structured,
            artifacts: done.artifacts,
            structured_truncated: false,
            artifacts_truncated: false,
        });
        c.finished_utc = Some(now);
        Some(c)
    }

    /// The end hook ([`Jobs::set_end_hook`]): job `id` ends now, before its final row.
    fn tell_end(&self, id: &JobId) {
        let hook = read(&self.end_hook);
        if let Some(hook) = hook {
            hook(id);
        }
    }

    /// The job leaves the queue and its lane.
    fn leave(&self, info: &Info) {
        {
            let mut q = self.queue();
            let lane = info.spec.lane.index();
            if q.lanes[lane].running.as_deref() == Some(info.id.as_str()) {
                q.lanes[lane].running = None;
            }
            q.jobs.remove(info.id.as_str());
            self.tell_busy(&mut q);
        }
        lock(&self.locks).remove(info.id.as_str());
        self.publish_queues();
        self.changed.send_modify(|n| *n += 1);
    }

    /// `JobCtx::set_substatus`. A job reaching `queued_in_engine` while a reason of its lane
    /// covers it (a pause that came after its POST was decided, CORE-160) has its prompt
    /// withdrawn as the pause would have.
    pub(crate) async fn handler_substatus(self: &Arc<Self>, id: &JobId, s: Substatus) {
        let scope = {
            let q = self.queue();
            match q.jobs.get(id.as_str()) {
                Some(a) if a.running => a.info.scope.clone(),
                _ => return,
            }
        };
        // A withdrawn attempt (CORE-160) no longer shows its own state.
        let live: Guard = |a| {
            a.running && !a.cancelling && !a.completing && a.withdrawal != Withdrawal::Withdrawn
        };
        self.apply(id.as_str(), &scope, Change::to(s), Some(live))
            .await;
        if s != Substatus::QueuedInEngine {
            return;
        }
        let lane = {
            let mut q = self.queue();
            let Queue { jobs, lanes, .. } = &mut *q;
            jobs.get_mut(id.as_str()).and_then(|a| {
                let lane = a.info.spec.lane;
                let covered = !lanes[lane.index()].holding(a.info.spec.priority).is_empty();
                (covered && a.withdrawable()).then(|| {
                    a.withdrawal = Withdrawal::Deciding;
                    lane
                })
            })
        };
        if let Some(lane) = lane {
            let (me, id) = (self.clone(), id.to_string());
            tokio::spawn(async move {
                me.withdraw_one(&id, None).await;
                me.publish_queue(lane);
            });
        }
    }

    /// `JobCtx::hold_if_paused`, and the retry loop's check before the next attempt (CORE-160;
    /// plan 4a ruling, 2026-10-24): when a reason of its lane covers running job `id`, which
    /// hasn't reached its engine, its attempt ends the way a withdrawal's does, with nothing
    /// withdrawn: its row goes to `queue_paused` (with `attempt`, when given; the engine id
    /// cleared when `clear_external`, for a prompt id persisted but never posted), and it
    /// waits again ([`Shared::requeue_withdrawn`]). `true` when it was held.
    pub(crate) async fn hold_if_paused(
        &self,
        id: &str,
        attempt: Option<u32>,
        clear_external: bool,
    ) -> bool {
        let scope = {
            let mut q = self.queue();
            let Queue { jobs, lanes, .. } = &mut *q;
            let Some(a) = jobs.get_mut(id) else {
                return false;
            };
            let covered = !lanes[a.info.spec.lane.index()]
                .holding(a.info.spec.priority)
                .is_empty();
            if !covered
                || !a.running
                || a.completing
                || a.cancelling
                || a.preempted
                || a.withdrawal != Withdrawal::None
            {
                return false;
            }
            a.withdrawal = Withdrawal::Withdrawn;
            a.held_shown = true;
            a.info.scope.clone()
        };
        tracing::info!(
            job_id = id,
            "a paused lane holds a job before it reaches its engine"
        );
        let mut c = Change::to(Substatus::QueuePaused);
        c.attempt = attempt;
        if clear_external {
            c.external_id = Some(None);
        }
        let held: Guard = |a| a.withdrawal == Withdrawal::Withdrawn && !a.cancelling;
        self.apply(id, &scope, c, Some(held)).await;
        true
    }

    /// `JobCtx::late_withdrawn` (plan 4a ruling, 2026-10-24): running job `id`'s prompt, whose
    /// withdrawal's delete went unseen, is gone after all. It ends the way a withdrawn attempt
    /// does: its row moves the id to `withdrawn_id` and shows `queue_paused` while a reason of
    /// its lane covers it (counted as withdrawn), else `waiting`; the next attempt's gone-check
    /// keeps the work once.
    pub(crate) async fn late_withdrawn(&self, id: &str, prompt_id: &str) {
        let (scope, lane, held) = {
            let mut q = self.queue();
            let Queue { jobs, lanes, .. } = &mut *q;
            let Some(a) = jobs.get_mut(id) else {
                return;
            };
            // A withdrawal still deciding is taken over: it changes only a `Deciding` value, and
            // its engine call sees the attempt's `cancel_sent` and doesn't withdraw.
            if !a.running
                || a.completing
                || a.cancelling
                || a.preempted
                || a.withdrawal == Withdrawal::Withdrawn
            {
                return;
            }
            let lane = a.info.spec.lane;
            let held = !lanes[lane.index()].holding(a.info.spec.priority).is_empty();
            a.withdrawal = Withdrawal::Withdrawn;
            a.held_shown = held;
            (a.info.scope.clone(), lane, held)
        };
        let to = if held {
            Substatus::QueuePaused
        } else {
            Substatus::Waiting
        };
        let c = Change {
            external_id: Some(None),
            withdrawn_id: Some(Some(prompt_id.to_string())),
            ..Change::to(to)
        };
        let withdrawn: Guard = |a| a.withdrawal == Withdrawal::Withdrawn && !a.cancelling;
        if self.apply(id, &scope, c, Some(withdrawn)).await.is_some() && held {
            Self::count_withdrawn(&mut self.queue(), lane);
            self.publish_queue(lane);
        }
    }

    /// Counts one withdrawn prompt of `lane`'s pause, only while the lane is still paused (a
    /// withdrawal decided after a resume reset the count belongs to no pause).
    fn count_withdrawn(q: &mut Queue, lane: Lane) {
        let state = &mut q.lanes[lane.index()];
        if !state.reasons.is_empty() {
            state.withdrawn += 1;
        }
    }

    /// `JobCtx::lane_paused`: whether a reason of job `id`'s lane covers its class now.
    pub(crate) fn lane_paused(&self, id: &str) -> bool {
        let q = self.queue();
        q.jobs.get(id).is_some_and(|a| {
            !q.lanes[a.info.spec.lane.index()]
                .holding(a.info.spec.priority)
                .is_empty()
        })
    }

    /// `JobCtx::withdraw_waited_out` (CORE-160; Appendix H "Jobs"): while a reason of its lane
    /// covers running job `id`, which is waiting out `prompt_id`, the prompt of the job it
    /// re-runs, that prompt is withdrawn as a pause withdraws a pending one
    /// ([`Shared::withdraw_one`]: the engine's [`Withdraw`], the fail point, the row, the
    /// count, the attempt's end). A job with external side effects, or one ending, cancelled,
    /// preempted or held already, is left alone (`NotPending`). The lane's state is published.
    pub(crate) async fn withdraw_waited_out(
        self: &Arc<Self>,
        id: &str,
        prompt_id: &str,
    ) -> WithdrawOutcome {
        let lane = {
            let mut q = self.queue();
            let Queue { jobs, lanes, .. } = &mut *q;
            let Some(a) = jobs.get_mut(id) else {
                return WithdrawOutcome::NotPending;
            };
            let lane = a.info.spec.lane;
            if lanes[lane.index()].holding(a.info.spec.priority).is_empty()
                || !a.running
                || a.completing
                || a.cancelling
                || a.preempted
                || a.withdrawal != Withdrawal::None
                || a.info.spec.external_side_effects
            {
                return WithdrawOutcome::NotPending;
            }
            a.withdrawal = Withdrawal::Deciding;
            lane
        };
        let outcome = self.withdraw_one(id, Some(prompt_id)).await;
        self.publish_queue(lane);
        outcome
    }

    /// `JobCtx::settle_withdrawn`: the prompt a pause withdrew is known gone (`follow` is
    /// `None`) or is still the job's (`follow` names it, and it becomes the engine id again);
    /// either way `withdrawn_id` is cleared (CORE-160, CORE-120). A retry's summary is
    /// published then, since its `waiting_for_earlier_prompt` has changed.
    pub(crate) async fn handler_settle_withdrawn(
        &self,
        id: &JobId,
        follow: Option<&str>,
        trace_id: &str,
    ) -> Result<(), ErrorBody> {
        let c = Change {
            external_id: follow.map(|f| Some(f.to_string())),
            withdrawn_id: Some(None),
            ..Change::default()
        };
        let (scope, row) = self.handler_row_of(id, c, trace_id).await?;
        // A retry no longer waits for the prompt it inherited: its summary says so at once
        // (`waiting_for_earlier_prompt`, Appendix G "Withdrawal"), not at its next state change.
        if row.retry_of.is_some() {
            self.announce_live(id.as_str(), &scope).await;
        }
        Ok(())
    }

    /// `JobCtx::set_external_id`: a guarded update of the running job's row (never a final
    /// one), without an announcement.
    pub(crate) async fn handler_external_id(
        &self,
        id: &JobId,
        external_id: Option<&str>,
        trace_id: &str,
    ) -> Result<(), ErrorBody> {
        let c = Change {
            external_id: Some(external_id.map(str::to_string)),
            ..Change::default()
        };
        self.handler_row(id, c, trace_id).await
    }

    /// A guarded update of the running job's row (never a final one) by its handler, without
    /// an announcement.
    async fn handler_row(&self, id: &JobId, c: Change, trace_id: &str) -> Result<(), ErrorBody> {
        self.handler_row_of(id, c, trace_id).await.map(|_| ())
    }

    /// [`Shared::handler_row`], giving back the job's scope and its row after the change.
    async fn handler_row_of(
        &self,
        id: &JobId,
        c: Change,
        trace_id: &str,
    ) -> Result<(Scope, JobRow), ErrorBody> {
        let scope = {
            let q = self.queue();
            match q.jobs.get(id.as_str()) {
                Some(a) if a.running && !a.completing => a.info.scope.clone(),
                _ => return Err(job_unknown(id.as_str(), trace_id)),
            }
        };
        let lock = self.job_lock(id.as_str());
        let _serial = lock.lock().await;
        match record::update(scope.db(), id.as_str(), c, self.now()).await {
            Ok(Some((_, row))) => Ok((scope, row)),
            Ok(None) => Err(job_unknown(id.as_str(), trace_id)),
            Err(e) => Err(state_unavailable(&e, trace_id)),
        }
    }

    /// `JobCtx::uuid`.
    pub(crate) fn uuid(&self) -> String {
        self.ids.uuid()
    }

    /// `JobCtx::progress`.
    pub(crate) fn progress(&self, id: &JobId, value: u64, max: u64, node: Option<&str>) {
        let progress = Progress {
            value,
            max,
            node: node.map(str::to_string),
        };
        let (mono, wall) = (self.clock.monotonic(), self.now_ms());
        let back = {
            let mut q = self.queue();
            q.jobs.get_mut(id.as_str()).and_then(|a| {
                a.progress = Some(progress.clone());
                a.last_progress = Some(mono);
                a.report.last_progress_ms = Some(wall);
                if let Some(current) = a.report.subtasks.last_mut() {
                    current.value = Some(value);
                    current.max = Some(max);
                }
                std::mem::take(&mut a.unresponsive).then_some(())
            })
        };
        let mut data = json!({"kind": "progress", "value": value, "max": max});
        if let Some(node) = &progress.node {
            data["node"] = Value::from(node.as_str());
        }
        self.events.publish(&format!("job:{id}"), data);
        if back.is_some() {
            self.publish_unresponsive(id.as_str(), false);
        }
    }

    /// `JobCtx::set_phase` (Appendix G "Phase"): a new phase is added to the job's subtasks;
    /// the one before it keeps only its name.
    pub(crate) fn set_phase(self: &Arc<Self>, id: &JobId, phase: &str) {
        self.set_phase_where(id, phase, |_| true);
    }

    /// [`Shared::set_phase`] while `when` holds for the job, judged under the queue's lock.
    fn set_phase_where(self: &Arc<Self>, id: &JobId, phase: &str, when: impl Fn(&Active) -> bool) {
        let scope = {
            let mut q = self.queue();
            let Some(a) = q.jobs.get_mut(id.as_str()) else {
                return;
            };
            if !when(a) || a.report.phase.as_deref() == Some(phase) {
                return;
            }
            if let Some(before) = a.report.subtasks.last_mut() {
                before.value = None;
                before.max = None;
            }
            a.report.subtasks.push(Subtask {
                name: phase.to_string(),
                value: None,
                max: None,
            });
            a.report.phase = Some(phase.to_string());
            a.info.scope.clone()
        };
        let (shared, id) = (self.clone(), id.to_string());
        tokio::spawn(event_span::in_current(async move {
            shared.announce_live(&id, &scope).await;
        }));
    }

    /// Changes what a running job's run reported (`JobCtx::mark_cached` and the like).
    pub(crate) fn report(&self, id: &JobId, f: impl FnOnce(&mut RunReport)) {
        if let Some(a) = self.queue().jobs.get_mut(id.as_str()) {
            f(&mut a.report);
        }
    }

    /// `JobCtx::node_started`: a sign of life, `indeterminate` until measured.
    pub(crate) fn node_started(&self, id: &JobId) {
        let (mono, wall) = (self.clock.monotonic(), self.now_ms());
        let back = {
            let mut q = self.queue();
            q.jobs.get_mut(id.as_str()).and_then(|a| {
                a.last_progress = Some(mono);
                a.report.last_progress_ms = Some(wall);
                a.report.indeterminate = true;
                std::mem::take(&mut a.unresponsive).then_some(())
            })
        };
        if back.is_some() {
            self.publish_unresponsive(id.as_str(), false);
        }
    }

    /// Unix milliseconds now.
    fn now_ms(&self) -> i64 {
        self.clock
            .utc_now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
    }

    /// `{kind: "unresponsive", on}` on `job:<id>` (ARCH-072).
    fn publish_unresponsive(&self, id: &str, on: bool) {
        if on {
            tracing::info!(
                job_id = id,
                "a running job has reported nothing for the stall time; it keeps running"
            );
        }
        self.events.publish(
            &format!("job:{id}"),
            json!({"kind": "unresponsive", "on": on}),
        );
    }

    /// The stall rule (ARCH-072; Appendix G): a job `running` in `executing` whose newest sign
    /// of life (or, before any, its start of executing) is the stall time or more ago is
    /// `unresponsive`; a flip either way is published. It never cancels anything.
    fn check_unresponsive(&self) {
        let now = self.clock.monotonic();
        let stall = *self
            .stall_after
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let mut flips = Vec::new();
        {
            let mut q = self.queue();
            for (id, a) in &mut q.jobs {
                let stalled = a.running
                    && !a.completing
                    && a.substatus == Some(Substatus::Executing)
                    && a.exec_start.is_some_and(|start| {
                        let since = a.last_progress.filter(|t| *t >= start).unwrap_or(start);
                        now.saturating_sub(since) >= stall
                    });
                if stalled != a.unresponsive {
                    a.unresponsive = stalled;
                    flips.push((id.clone(), stalled, a.span.clone()));
                }
            }
        }
        // In the job's span: this runs from the periodic check, outside it.
        for (id, on, span) in flips {
            match span {
                Some(span) => span.enter(|| self.publish_unresponsive(&id, on)),
                None => self.publish_unresponsive(&id, on),
            }
        }
    }

    /// The watchdog (ARCH-072, CORE-126): a running job past [`watchdog_slow`] since its
    /// attempt became `executing` is flagged `watchdog: "slow"` once, with a `watchdog` event
    /// on `job:<id>`. It never cancels.
    fn watchdog(self: &Arc<Self>) {
        let now = self.clock.monotonic();
        let slow: Vec<(String, Scope, Option<Arc<event_span::Span>>)> = {
            let mut q = self.queue();
            q.jobs
                .iter_mut()
                .filter(|(_, a)| a.running && !a.completing && !a.slow)
                .filter(|(_, a)| {
                    let limit = watchdog_limit(a.info.spec.expected_secs, a.info.wall.as_ref());
                    a.exec_start
                        .zip(limit)
                        .is_some_and(|(start, limit)| now.saturating_sub(start) > limit)
                })
                .map(|(id, a)| {
                    a.slow = true;
                    (id.clone(), a.info.scope.clone(), a.span.clone())
                })
                .collect()
        };
        for (id, scope, span) in slow {
            let shared = self.clone();
            // In the job's span: this runs from the periodic check, outside it.
            tokio::spawn(event_span::in_span(span, async move {
                tracing::info!(job_id = %id, "a job runs past its watchdog bound (3 times its expected time, or its history's); it keeps running");
                let c = Change {
                    watchdog: Some("slow".to_string()),
                    ..Change::default()
                };
                // Still in the attempt that was slow (not in a backoff, not ending).
                let live: Guard = |a| a.running && !a.completing && a.exec_start.is_some();
                if shared.apply(&id, &scope, c, Some(live)).await.is_some() {
                    shared.events.publish(
                        &format!("job:{id}"),
                        json!({"kind": "watchdog", "watchdog": "slow"}),
                    );
                }
            }));
        }
    }

    /// `lane`'s pause now.
    fn queue_state(&self, lane: Lane) -> QueueState {
        Self::lane_state(&self.queue(), lane)
    }

    /// The queued jobs a lane's pause or a restart holds now, each with when its hold began
    /// ([`Jobs::held_jobs`]).
    fn held_jobs(&self) -> Vec<(String, i64)> {
        let q = self.queue();
        let mut held: Vec<(String, i64)> = q
            .jobs
            .iter()
            .filter_map(|(id, a)| {
                let lane = &q.lanes[a.info.spec.lane.index()];
                // Not queued (running, ending): no hold.
                if a.hold_reasons(lane).is_empty() {
                    return None;
                }
                let paused = (!lane.holding(a.info.spec.priority).is_empty())
                    .then_some(lane.paused_since_utc)
                    .flatten();
                let restart = a.restart_held.then_some(a.restart_held_since_utc).flatten();
                let began = match (paused, restart) {
                    (Some(p), Some(r)) => p.min(r),
                    (one, other) => one.or(other).unwrap_or(a.waiting_since_utc),
                };
                Some((id.clone(), began.max(a.waiting_since_utc)))
            })
            .collect();
        held.sort();
        held
    }

    /// `lane`'s pause in `q`.
    fn lane_state(q: &Queue, lane: Lane) -> QueueState {
        let state = &q.lanes[lane.index()];
        let (mut held, mut restart_held) = (0u32, 0u32);
        for a in q.jobs.values().filter(|a| a.info.spec.lane == lane) {
            if !a.hold_reasons(state).is_empty() {
                held += 1;
            }
            if a.restart_held && !a.running && !a.completing {
                restart_held += 1;
            }
        }
        QueueState {
            lane: match lane {
                Lane::GpuHeavy => QueueLane::GpuHeavy,
                Lane::Cpu => QueueLane::Cpu,
            },
            paused: !state.reasons.is_empty(),
            reasons: state.reasons.iter().map(|r| r.wire().to_string()).collect(),
            held,
            restart_held,
            withdrawn: state.withdrawn,
        }
    }

    /// `{kind: "queue", state}` on `jobs` (Appendix G), when `lane`'s state changed since it
    /// was last published. Published under the queue lock, so the events go out in the order the
    /// states were taken.
    fn publish_queue(&self, lane: Lane) {
        let mut q = self.queue();
        let state = Self::lane_state(&q, lane);
        let last = &mut q.published[lane.index()];
        let unchanged = match last {
            Some(last) => *last == state,
            None => {
                state.held == 0 && state.restart_held == 0 && state.withdrawn == 0 && !state.paused
            }
        };
        if unchanged {
            return;
        }
        *last = Some(state.clone());
        let state = serde_json::to_value(state).expect("a queue state serialises");
        self.events
            .publish("jobs", json!({"kind": "queue", "state": state}));
    }

    /// [`Shared::publish_queue`] for every lane.
    fn publish_queues(&self) {
        for lane in Lane::ALL {
            self.publish_queue(lane);
        }
    }

    /// Releases `lane`'s jobs a restart holds (P4a-R41); the next pump shows them.
    fn release_held(q: &mut Queue, lane: Lane) {
        for a in q.jobs.values_mut().filter(|a| a.info.spec.lane == lane) {
            a.restart_held = false;
        }
    }

    /// Withdraws the pending prompt of running job `id` (marked `Deciding` by the pause):
    /// only its engine's [`Withdraw`] says whether it was still pending. A withdrawn job's
    /// attempt is told to end, and only then, after the fail point `jobs.after_withdraw` (only
    /// its `abort` means anything: an error is logged and the withdrawal goes on), its row
    /// changes: the engine id moves to `withdrawn_id`, kept until the next attempt knows the
    /// old prompt gone (CORE-120), and it is `queue_paused` (Appendix G "Withdrawal").
    /// `waited_out` ([`Shared::withdraw_waited_out`]) names the earlier prompt a retry waits out
    /// instead of the row's own engine id. The engine's answer comes back.
    async fn withdraw_one(self: &Arc<Self>, id: &str, waited_out: Option<&str>) -> WithdrawOutcome {
        let decided = |me: &Self, w: Withdrawal| {
            if let Some(a) = me.queue().jobs.get_mut(id)
                && a.withdrawal == Withdrawal::Deciding
            {
                a.withdrawal = w;
            }
        };
        let Some((scope, engine, lane)) = self
            .queue()
            .jobs
            .get(id)
            .and_then(|a| Some((a.info.scope.clone(), a.info.spec.engine?, a.info.spec.lane)))
        else {
            decided(self, Withdrawal::None);
            return WithdrawOutcome::NotPending;
        };
        let withdrawer = read(&self.withdrawers).get(&engine).cloned();
        let external_id = match waited_out {
            Some(prompt_id) => Some(prompt_id.to_string()),
            None => match record::get(scope.db(), id).await {
                Ok(Some(row)) if row.substatus == Some(Substatus::QueuedInEngine) => {
                    row.external_id
                }
                _ => None,
            },
        };
        let (Some(withdrawer), Some(external_id)) = (withdrawer, external_id) else {
            decided(self, Withdrawal::None);
            return WithdrawOutcome::NotPending;
        };
        let job = JobId(id.to_string());
        let outcome = withdrawer.withdraw(&job, &external_id).await;
        if outcome != WithdrawOutcome::Withdrawn {
            // A waited-out prompt is asked about at each poll: only an answer that changes
            // something is logged.
            if waited_out.is_none() || outcome == WithdrawOutcome::AlreadyStarted {
                tracing::info!(job_id = id, outcome = ?outcome, "a paused lane's prompt was not withdrawn; it runs on");
            }
            decided(self, Withdrawal::None);
            return outcome;
        }
        if let Err(e) = self.failpoints.hit("jobs.after_withdraw") {
            tracing::info!(job_id = id, error = %e, "fail point jobs.after_withdraw");
        }
        // Only while still deciding: a late "gone" may have taken the withdrawal over, and then
        // its row and count are that path's.
        {
            let mut q = self.queue();
            match q.jobs.get_mut(id) {
                Some(a) if a.withdrawal == Withdrawal::Deciding => {
                    a.withdrawal = Withdrawal::Withdrawn;
                    a.held_shown = true;
                }
                _ => return outcome,
            }
        }
        tracing::info!(job_id = id, prompt_id = %external_id, "a paused lane's pending prompt was withdrawn");
        // The row first, then the attempt ends: the attempt writes nothing once withdrawn.
        let c = Change {
            external_id: Some(None),
            withdrawn_id: Some(Some(external_id.clone())),
            ..Change::to(Substatus::QueuePaused)
        };
        let withdrawn: Guard = |a| a.withdrawal == Withdrawal::Withdrawn && !a.cancelling;
        // Counted only once its row says so: a job cancelled meanwhile ends cancelled.
        if self.apply(id, &scope, c, Some(withdrawn)).await.is_some() {
            Self::count_withdrawn(&mut self.queue(), lane);
        }
        if let Some(a) = self.queue().jobs.get_mut(id)
            && a.withdrawal == Withdrawal::Withdrawn
        {
            a.cancel.send_replace(true);
        }
        outcome
    }

    /// Whether a restart holds `row` ([`holdable`]); for a retry still waiting for the prompt
    /// of the job it re-runs, only when that job has no external side effects either
    /// (such work stays your decision after a restart). A row of that job that can't be read
    /// counts as having them.
    async fn restart_holds(&self, row: &JobRow, scope: &Scope) -> bool {
        if !holdable(row) {
            return false;
        }
        match (&row.retry_of, row.waits_for_earlier_prompt()) {
            (Some(of), true) => matches!(
                record::get(scope.db(), of).await,
                Ok(Some(original)) if !original.external_side_effects
            ),
            _ => true,
        }
    }

    /// Marks a job of this core that a shutdown leaves behind, as a recovery would; the
    /// completions of one that never started run (module docs, "Reservations").
    async fn persist_one(self: &Arc<Self>, info: &Info, started: bool) {
        let row = match record::get(info.scope.db(), info.id.as_str()).await {
            Ok(Some(row)) if !row.status.is_final() => row,
            Ok(_) => return,
            Err(e) => {
                tracing::info!(job_id = %info.id, error = %e, "a running job could not be marked interrupted; the next start's recovery marks it");
                return;
            }
        };
        // The restart hold (P4a-R41): a job that never reached an engine stays queued, so the
        // next start holds it rather than failing it. A retry still waiting for the prompt of
        // the job it re-runs is one, though its attempt runs.
        if (!started || row.waits_for_earlier_prompt())
            && self.restart_holds(&row, &info.scope).await
        {
            tracing::info!(job_id = %info.id, "a queued job is left queued at shutdown; the next start holds it");
            return;
        }
        let never = !started && never_ran(row.substatus);
        let c = interrupt_change(&row, self.now());
        if let Some(after) = self.apply(info.id.as_str(), &info.scope, c, None).await
            && never
            && let Some(ctx) = self.ctx_from_row(&after, &info.scope).await
        {
            self.run_completions(&ctx, &not_started(&info.trace_id), None)
                .await;
        }
    }

    /// The `PersistInterrupted` shutdown step (ARCH-021 step 3): nothing starts or ends any
    /// more; the jobs still queued or running are marked as a recovery would mark them; a job
    /// in its completions gets [`COMPLETION_GRACE`] to finish, and is then marked the same
    /// way (its result, written before its completions, is kept as salvaged artifacts).
    async fn persist_interrupted(self: &Arc<Self>) {
        let left: Vec<(Info, bool)> = {
            let mut q = self.queue();
            q.closed = true;
            q.lanes = Default::default();
            let ids: Vec<String> = q
                .jobs
                .iter()
                .filter(|(_, a)| !a.completing)
                .map(|(id, _)| id.clone())
                .collect();
            let left = ids
                .into_iter()
                .filter_map(|id| q.jobs.remove(&id))
                .map(|a| {
                    a.cancel.send_replace(true);
                    // A withdrawn (or held) attempt winding down never reached its engine again:
                    // its row decides, as for a queued job (the restart hold).
                    (a.info, a.running && a.withdrawal != Withdrawal::Withdrawn)
                })
                .collect();
            self.tell_busy(&mut q);
            left
        };
        for (info, started) in &left {
            self.persist_one(info, *started).await;
        }
        let deadline = tokio::time::Instant::now() + COMPLETION_GRACE;
        loop {
            let mut changed = self.changed.subscribe();
            if !self.queue().jobs.values().any(|a| a.completing) {
                return;
            }
            tokio::select! {
                _ = changed.changed() => {}
                () = tokio::time::sleep_until(deadline) => break,
            }
        }
        // A job in its Record step writes its own final state (module docs, "Crash windows").
        let late: Vec<Info> = {
            let mut q = self.queue();
            let ids: Vec<String> = q
                .jobs
                .iter()
                .filter(|(_, a)| !a.recording)
                .map(|(id, _)| id.clone())
                .collect();
            let late = ids
                .into_iter()
                .filter_map(|id| q.jobs.remove(&id))
                .map(|a| a.info)
                .collect();
            self.tell_busy(&mut q);
            late
        };
        for info in &late {
            tracing::info!(job_id = %info.id, "a job's completions did not finish before the shutdown; it is marked interrupted");
            self.persist_one(info, true).await;
        }
    }
}

/// Whether a job in `substatus` never started (it was waiting for its turn or for VRAM, or
/// held).
fn never_ran(substatus: Option<Substatus>) -> bool {
    matches!(
        substatus,
        Some(Substatus::Waiting | Substatus::WaitingForVram | Substatus::QueuePaused)
    )
}

/// The kind of a director task (CORE-118): never held by a restart (ARCH-022 until the
/// director plan).
const DIRECTOR_TASK_KIND: &str = "assistant_task";
/// `backup.restore`'s job: what it restores lives in the core's memory only (no path is in its
/// row, Appendix L "Paths"), so a restart never holds it: it is interrupted with
/// `core.draining`, and `job.retry` says to start it again.
const RESTORE_KIND: &str = "backup.restore";

/// Whether a restart holds `row` (P4a-R41; Appendix G "Restart hold"): a queued job that never
/// reached an engine (`waiting`, `waiting_for_vram` or `queue_paused`, and no engine id),
/// other than a director task, a restore ([`RESTORE_KIND`], Appendix L) and a job the core
/// submitted itself. A retry still waiting for the prompt of the job it re-runs (`submitting`
/// with `retry_of` and `withdrawn_id`, [`JobRow::waits_for_earlier_prompt`]) and no engine id of
/// its own is one too: its prompt id is persisted before it is posted (CORE-120), so it posted
/// nothing, and its next attempt asks about `withdrawn_id` before it posts. Such a retry with
/// external side effects is not ([`Shared::restart_holds`] also checks the job it re-runs).
fn holdable(row: &JobRow) -> bool {
    row.status == JobStatus::Queued
        && (never_ran(row.substatus)
            || (row.waits_for_earlier_prompt() && !row.external_side_effects))
        && row.external_id.is_none()
        && row.kind != DIRECTOR_TASK_KIND
        && row.kind != RESTORE_KIND
        && !cores_own(row)
}

/// Whether the core submitted `row`'s job itself (origin `core`, such as `comfy.inventory`).
fn cores_own(row: &JobRow) -> bool {
    row.started_by
        .as_ref()
        .is_some_and(|s| s.surface == Surface::Core)
}

/// How a job without a final state is interrupted (ARCH-022, CORE-128).
/// A job with external side effects whose work may have happened is `interrupted_unknown`,
/// never plain `interrupted`: it was `submitting`, `executing`, `ingesting` or `cancelling` (an
/// engine job or not, ruling P3-R29), or its row holds an engine id (a recovery that couldn't take it up, an
/// adopted job waiting for its turn; ruling P3-R21). Either way the row gets [`stopped_error`] in
/// place of any earlier attempt's error.
fn interrupt_change(row: &JobRow, now: i64) -> Change {
    let maybe_sent = matches!(
        row.substatus,
        Some(
            Substatus::Submitting
                | Substatus::Executing
                | Substatus::Ingesting
                | Substatus::Cancelling
        )
    ) || row.external_id.is_some();
    if row.external_side_effects && maybe_sent {
        let mut c = Change::to(Substatus::InterruptedUnknown);
        c.error = Some(Some(stopped_error(row, RetryHow::Resolve)));
        c
    } else {
        let mut c = Change::to(Substatus::Interrupted);
        let how = retry_of_end(row.origin.is_some(), row.external_side_effects, true);
        c.error = Some(Some(stopped_error(row, how)));
        c.finished_utc = Some(now);
        c
    }
}

impl Jobs {
    /// The jobs of a core. Registers the `job:` topic snapshots on `events`.
    pub fn new(
        states: Arc<StateRegistry>,
        hub: Arc<WorkspaceHub>,
        events: Arc<EventBus>,
        clock: Arc<dyn Clock>,
        ids: Arc<dyn IdSource>,
        failpoints: Arc<FailPoints>,
    ) -> Arc<Jobs> {
        let shared = Arc::new(Shared {
            states,
            hub,
            events: events.clone(),
            clock,
            ids,
            failpoints,
            handlers: RwLock::new(HashMap::new()),
            admission: RwLock::new(Arc::new(AlwaysAdmit)),
            completions: RwLock::new(Vec::new()),
            restart_sink: RwLock::new(None),
            recovered_sink: RwLock::new(None),
            end_hook: RwLock::new(None),
            unknown_windows: Mutex::new(HashMap::new()),
            reservations: RwLock::new(Arc::new(NoReservations)),
            drain: RwLock::new(None),
            preempt: AtomicBool::new(false),
            queue: Mutex::new(Queue::default()),
            changed: watch::Sender::new(0),
            recovered: Mutex::new(HashMap::new()),
            order_seeded: OnceCell::new(),
            locks: Mutex::new(HashMap::new()),
            adopted: Mutex::new(HashSet::new()),
            withdrawers: RwLock::new(HashMap::new()),
            stall_after: RwLock::new(STALL_AFTER),
            estimator: RwLock::new(None),
        });
        events.register_snapshot("job:", Arc::new(JobSnapshots(Arc::downgrade(&shared))));
        Arc::new(Jobs { shared })
    }

    /// Adds `h` for its kind (a later one for the same kind replaces it).
    pub fn register(&self, h: Arc<dyn JobHandler>) {
        self.shared
            .handlers
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(h.kind(), h);
    }

    /// Replaces the admission (the core sets the GPU scheduler).
    pub fn set_admission(&self, a: Arc<dyn Admission>) {
        *self
            .shared
            .admission
            .write()
            .unwrap_or_else(PoisonError::into_inner) = a;
    }

    /// Tells `sink` the jobs each recovery holds (P4a-R41), in queue order, once per recovery
    /// that holds any: the suite's and the default workspace's at start, another workspace's
    /// when it is first used.
    pub fn set_restart_hold_sink(&self, sink: RestartHoldSink) {
        *self
            .shared
            .restart_sink
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(sink);
    }

    /// Tells `sink` each workspace right after its jobs were recovered, once per core run: the
    /// default one at start, another when it is first used. A read-only one isn't recovered.
    pub fn set_recovered_sink(&self, sink: RecoveredSink) {
        *self
            .shared
            .recovered_sink
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(sink);
    }

    /// Adds a completion; they run in the order they were added (Meter before Caps). Add them
    /// before the core's first recovery, which runs them for jobs that never started.
    pub fn add_completion(&self, c: Arc<dyn JobCompletion>) {
        self.shared
            .completions
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .push(c);
    }

    /// Replaces the reservation hand-over (Task 16; [`NoReservations`] until then).
    pub fn set_reservations(&self, r: Arc<dyn Reservations>) {
        *self
            .shared
            .reservations
            .write()
            .unwrap_or_else(PoisonError::into_inner) = r;
    }

    /// From the moment `drain` is cancelled (the lifecycle's drain token), no queued job
    /// starts and no interrupted job is re-run (module docs, "Draining").
    pub fn stop_on_drain(&self, drain: CancellationToken) {
        *self
            .shared
            .drain
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(drain);
    }

    /// Sets the estimator a job takes its estimate from at submission (CORE-161; the core sets
    /// it over its telemetry). Without one, jobs have no estimate.
    pub fn set_estimator(&self, e: Arc<Estimator>) {
        *self
            .shared
            .estimator
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(e);
    }

    /// The estimate of a job of `kind` with estimate key `key` now (`job.estimate`): the
    /// estimator's; without one, nothing is known (`no_key` without a key, else
    /// `no_history`).
    pub async fn estimate(&self, kind: &str, key: Option<&str>) -> Estimate {
        match read(&self.shared.estimator) {
            Some(e) => e.estimate(kind, key).await,
            None if key.is_none() => estimate::unknown(UnknownReason::NoKey),
            None => estimate::unknown(UnknownReason::NoHistory),
        }
    }

    /// `[jobs] preempt_agent_batches` (CORE-125; default `false`).
    pub fn set_preempt_agent_batches(&self, on: bool) {
        self.shared.preempt.store(on, Ordering::SeqCst);
    }

    /// Looks at the lanes again (a job waiting for VRAM may start now) and runs the watchdog.
    /// The core calls it on every telemetry sample; it never blocks.
    pub fn kick(&self) {
        self.shared.pump();
        self.shared.watchdog();
    }

    /// Submits `spec` in `caller`'s scope and returns it `queued` (ARCH-034): its row and its
    /// jobs log line are written first, and the call's reservation passes to it. With an
    /// idempotency key, the job that key made before is returned (CORE-016). A retry's job
    /// (`caller.retry_of`) is in the retrying caller's class (Appendix F). Sets
    /// `caller.submitted`.
    ///
    /// # Errors
    /// `idempotency.conflict`, `core.draining` after the shutdown step, `state.unavailable`,
    /// `core.bug` for a kind no handler runs or a second job from one call.
    pub async fn submit(
        &self,
        caller: &JobCaller,
        mut spec: JobSpec,
    ) -> Result<JobSummary, ErrorBody> {
        let s = &self.shared;
        if let Some(first) = caller.submitted.get() {
            return Err(ErrorBody::new(
                &codes::CORE_BUG,
                format!(
                    "A tool call submitted a second job after {first}; one call submits at most one. This is a bug in LILITH."
                ),
                caller.trace_id.clone(),
            ));
        }
        let scope = s.scope_of(caller);
        s.ensure_recovered(&scope)
            .await
            .map_err(|e| state_unavailable(&e, &caller.trace_id))?;
        // A retry keeps the batch and the index of the job it retries (Appendix G).
        let batch = match &caller.retry_of {
            None => None,
            Some(of) => record::get(scope.db(), of.as_str())
                .await
                .map_err(|e| state_unavailable(&e, &caller.trace_id))?
                .map(|r| (r.batch_id, r.batch_index)),
        };
        if caller.retry_of.is_some() {
            spec.priority =
                Priority::for_caller(&caller.caller, spec.priority == Priority::Interactive);
        }
        let new = NewJob {
            spec,
            trace_id: caller.trace_id.clone(),
            idem: caller
                .idem_key
                .as_ref()
                .map(|key| (caller.idem_scope.clone(), key.clone())),
            caller_scope: Some(caller.idem_scope.clone()),
            reservation: caller.reservation.clone(),
            owner: caller.call_id.clone(),
            retry_of: caller.retry_of.as_ref().map(|j| j.0.clone()),
            origin: caller.origin.clone(),
            started_by: Some(StartedBy::of(caller)),
            batch,
        };
        let row = s.submit_new(&scope, new).await?;
        caller.submitted.set(JobId(row.job_id.clone()));
        Ok(s.submitted_summary(&row))
    }

    /// Submits `specs` as one batch in `caller`'s scope (P4a-R13; `test.job {batch}`): every
    /// job shares one `batch_id`, each with its index in order, all written in one
    /// transaction. The call's reservation passes to the first; with an idempotency key, the
    /// batch that key made before is returned. Sets `caller.submitted` to the first job.
    ///
    /// # Errors
    /// As [`Jobs::submit`]; `params.invalid` for no spec, or a retry.
    pub async fn submit_batch(
        &self,
        caller: &JobCaller,
        specs: Vec<JobSpec>,
    ) -> Result<Vec<JobSummary>, ErrorBody> {
        let s = &self.shared;
        if specs.is_empty() || caller.retry_of.is_some() {
            return Err(params_invalid(
                "a batch is at least one job, and never a retry".to_string(),
                &caller.trace_id,
            ));
        }
        if let Some(first) = caller.submitted.get() {
            return Err(ErrorBody::new(
                &codes::CORE_BUG,
                format!(
                    "A tool call submitted a second job after {first}; one call submits at most one. This is a bug in LILITH."
                ),
                caller.trace_id.clone(),
            ));
        }
        let scope = s.scope_of(caller);
        s.ensure_recovered(&scope)
            .await
            .map_err(|e| state_unavailable(&e, &caller.trace_id))?;
        let news = specs
            .into_iter()
            .enumerate()
            .map(|(i, spec)| NewJob {
                spec,
                trace_id: caller.trace_id.clone(),
                // The key goes on the first job: it gives back the whole batch.
                idem: caller
                    .idem_key
                    .as_ref()
                    .filter(|_| i == 0)
                    .map(|key| (caller.idem_scope.clone(), key.clone())),
                caller_scope: Some(caller.idem_scope.clone()),
                reservation: caller.reservation.clone().filter(|_| i == 0),
                owner: caller.call_id.clone(),
                retry_of: None,
                origin: caller.origin.clone(),
                started_by: Some(StartedBy::of(caller)),
                batch: None,
            })
            .collect();
        let rows = s.submit_many(&scope, news).await?;
        if let Some(first) = rows.first() {
            caller.submitted.set(JobId(first.job_id.clone()));
        }
        Ok(rows.iter().map(|r| s.submitted_summary(r)).collect())
    }

    /// Job `id` of `caller`'s scope.
    ///
    /// # Errors
    /// `job.unknown`; `state.unavailable`.
    pub async fn get(&self, caller: &JobCaller, id: &JobId) -> Result<JobSummary, ErrorBody> {
        let s = &self.shared;
        let row = self.row_of(caller, id).await?;
        Ok(s.summary_as(&row, is_owner(&caller.caller)))
    }

    /// Job `id`'s row in `caller`'s scope, after its recovery.
    async fn row_of(&self, caller: &JobCaller, id: &JobId) -> Result<JobRow, ErrorBody> {
        let s = &self.shared;
        let scope = s.scope_of(caller);
        s.ensure_recovered(&scope)
            .await
            .map_err(|e| state_unavailable(&e, &caller.trace_id))?;
        record::get(scope.db(), id.as_str())
            .await
            .map_err(|e| state_unavailable(&e, &caller.trace_id))?
            .ok_or_else(|| job_unknown(id.as_str(), &caller.trace_id))
    }

    /// [`Jobs::get`], with the tool call that made the job when one did: the diagnostics
    /// bundle's `job.json` (Appendix G "Diagnostics").
    ///
    /// # Errors
    /// As [`Jobs::get`].
    pub async fn get_with_origin(
        &self,
        caller: &JobCaller,
        id: &JobId,
    ) -> Result<(JobSummary, Option<JobOrigin>), ErrorBody> {
        let s = &self.shared;
        let row = self.row_of(caller, id).await?;
        // The bundle's `job.json` keeps the whole result, the executed graph included: the
        // one summary that does (`get` serves the shown one).
        let mut summary = s.summary(&row);
        summary.result.clone_from(&row.result);
        // Never a path, though (Appendix L "Paths").
        if let Some(result) = summary.result.as_mut() {
            record::without_owner_keys(&row.kind, &mut result.structured);
        }
        Ok((summary, row.origin))
    }

    /// The jobs of `caller`'s scope that `f` selects, newest first, and the cursor of the next
    /// page (`None` on the last).
    ///
    /// # Errors
    /// `params.invalid` for a `limit` outside 1–500, a cursor this didn't give or a `status`
    /// name [`StatusSel`] doesn't take; `state.unavailable`.
    pub async fn list(
        &self,
        caller: &JobCaller,
        f: JobFilter,
    ) -> Result<(Vec<JobSummary>, Option<String>), ErrorBody> {
        let s = &self.shared;
        let trace_id = &caller.trace_id;
        let limit = f.limit.unwrap_or(100);
        if !(1..=500).contains(&limit) {
            return Err(params_invalid(
                format!("limit must be 1–500, not {limit}"),
                trace_id,
            ));
        }
        if let Some(Err(name)) = f.status.as_ref().map(StatusSel::columns) {
            return Err(params_invalid(
                format!(
                    "status {name:?} is not one of {} or \"{FINISHED}\"",
                    STATUS_NAMES.join(", ")
                ),
                trace_id,
            ));
        }
        let bad_cursor =
            |c: &str| params_invalid(format!("{c:?} is not a jobs.list cursor"), trace_id);
        let queue_order = f.order == Some(ListOrder::Queue);
        let (before, after) = match &f.cursor {
            None => (None, None),
            Some(c) if queue_order => (
                None,
                Some(QueuePlace::parse(c).ok_or_else(|| bad_cursor(c))?),
            ),
            Some(c) => (Some(c.parse::<i64>().map_err(|_| bad_cursor(c))?), None),
        };
        // `updated` is kept in whole seconds: a `since` with a fractional part keeps the jobs
        // updated in its own second (Appendix G), so the rows updated after the second before.
        let since = match &f.since {
            None => None,
            Some(t) => Some(
                parse_rfc3339_ms(t)
                    .map(|ms| ms.div_euclid(1000) - i64::from(ms.rem_euclid(1000) != 0))
                    .ok_or_else(|| {
                        params_invalid(format!("since {t:?} is not an RFC 3339 time"), trace_id)
                    })?,
            ),
        };
        let scope = s.scope_of(caller);
        s.ensure_recovered(&scope)
            .await
            .map_err(|e| state_unavailable(&e, trace_id))?;
        if queue_order {
            // The jobs after the cursor's place, read a page (and one more) at a time and only
            // those, without their arguments.
            let wanted: Vec<(QueuePlace, String)> = s
                .queued_in_order(&scope)
                .into_iter()
                .filter(|(place, id)| {
                    after.as_ref().is_none_or(|a| place > a)
                        && f.ids.as_ref().is_none_or(|ids| ids.contains(id))
                })
                .collect();
            let want = limit as usize + 1;
            let (mut rows, mut places) = (Vec::new(), Vec::new());
            for chunk in wanted.chunks(want) {
                let mut cf = f.clone();
                cf.ids = Some(chunk.iter().map(|(_, id)| id.clone()).collect());
                let n = u32::try_from(chunk.len()).unwrap_or(u32::MAX);
                let read = record::list_brief(scope.db(), &cf, since, n, None)
                    .await
                    .map_err(|e| state_unavailable(&e, trace_id))?;
                let mut by_id: HashMap<String, JobRow> =
                    read.into_iter().map(|r| (r.job_id.clone(), r)).collect();
                for (place, id) in chunk {
                    if let Some(row) = by_id.remove(id) {
                        rows.push(row);
                        places.push(place);
                    }
                }
                if rows.len() >= want {
                    break;
                }
            }
            let page = s.page(&rows, limit as usize, is_owner(&caller.caller));
            let next = (page.len() < rows.len()).then(|| places[page.len() - 1].cursor());
            return Ok((page, next));
        }
        // One row more than the page: there is a next page only when it exists.
        let rows = record::list_brief(scope.db(), &f, since, limit + 1, before)
            .await
            .map_err(|e| state_unavailable(&e, trace_id))?;
        let page = s.page(&rows, limit as usize, is_owner(&caller.caller));
        let next = (page.len() < rows.len()).then(|| rows[page.len() - 1].seq.to_string());
        Ok((page, next))
    }

    /// Waits until job `id` of `caller`'s scope is done, or for `timeout`: the job, and whether
    /// it is done (AI-113). Done is final, or `interrupted_unknown`: such a job changes only
    /// when you resolve it, so waiting on it would never end (Appendix F, `job.wait`).
    ///
    /// # Errors
    /// `params.invalid` for a timeout outside 1–90 s; `job.unknown`; `state.unavailable`.
    pub async fn wait(
        &self,
        caller: &JobCaller,
        id: &JobId,
        timeout: Duration,
    ) -> Result<(JobSummary, bool), ErrorBody> {
        let trace_id = &caller.trace_id;
        if timeout < Duration::from_secs(1) || timeout > MAX_WAIT {
            return Err(params_invalid(
                format!(
                    "timeout_s must be 1–{}, not {}",
                    MAX_WAIT.as_secs(),
                    timeout.as_secs()
                ),
                trace_id,
            ));
        }
        let s = &self.shared;
        let scope = s.scope_of(caller);
        s.ensure_recovered(&scope)
            .await
            .map_err(|e| state_unavailable(&e, trace_id))?;
        let deadline = tokio::time::Instant::now() + timeout;
        let owner = is_owner(&caller.caller);
        loop {
            // Subscribed before the read, so a change in between wakes the wait.
            let mut changed = s.changed.subscribe();
            let row = record::get(scope.db(), id.as_str())
                .await
                .map_err(|e| state_unavailable(&e, trace_id))?
                .ok_or_else(|| job_unknown(id.as_str(), trace_id))?;
            if row.status.is_final() || row.substatus == Some(Substatus::InterruptedUnknown) {
                // Its jobs log line is written once `job.wait` says it is done.
                s.announced(id.as_str()).await;
                return Ok((s.summary_as(&row, owner), true));
            }
            tokio::select! {
                _ = changed.changed() => {}
                () = tokio::time::sleep_until(deadline) => return Ok((s.summary_as(&row, owner), false)),
            }
        }
    }

    /// Cancels job `id` of `caller`'s scope (CORE-146): a queued job is `cancelled` at once; a
    /// running one becomes `cancelling`, its handler is told, and its engine work is
    /// cancelled once; it is `cancelled` when its run ends. A job in its completions, or
    /// finished, is returned as it is. An `interrupted_unknown` job is yours to resolve
    /// (CORE-088, AI-029): from the app this makes it `cancelled` and runs its completions,
    /// with its reservation; an agent gets `confirm.unavailable`.
    ///
    /// # Errors
    /// `job.unknown`; `confirm.unavailable`; `state.unavailable`.
    pub async fn cancel(&self, caller: &JobCaller, id: &JobId) -> Result<JobSummary, ErrorBody> {
        let s = &self.shared;
        let trace_id = &caller.trace_id;
        let scope = s.scope_of(caller);
        s.ensure_recovered(&scope)
            .await
            .map_err(|e| state_unavailable(&e, trace_id))?;
        let current = |row: Option<JobRow>| {
            row.map(|r| s.summary(&r))
                .ok_or_else(|| job_unknown(id.as_str(), trace_id))
        };
        let row = record::get(scope.db(), id.as_str())
            .await
            .map_err(|e| state_unavailable(&e, trace_id))?;
        let Some(row) = row else {
            return current(None);
        };
        if row.status.is_final() {
            return current(Some(row));
        }
        let mine = s.queue().jobs.contains_key(id.as_str());
        if !mine && row.substatus == Some(Substatus::InterruptedUnknown) {
            return self.resolve_unknown(caller, &scope, row).await;
        }
        enum Act {
            Nothing,
            Queued(Box<Info>),
            Running(Option<(Arc<JobCtx>, Arc<dyn JobHandler>)>),
        }
        let act = {
            let mut q = s.queue();
            match q.jobs.get_mut(id.as_str()) {
                None => Act::Nothing,
                Some(a) if a.completing || a.cancelling => Act::Nothing,
                Some(a) if !a.running => {
                    // Its end begins now, so it never starts; its completions release
                    // whatever its call reserved.
                    a.completing = true;
                    Act::Queued(Box::new(a.info.clone()))
                }
                Some(a) => {
                    a.cancelling = true;
                    a.cancel.send_replace(true);
                    let engine = if a.engine_cancel_sent {
                        None
                    } else {
                        a.ctx.clone().and_then(|c| {
                            a.engine_cancel_sent = true;
                            s.handler(a.info.spec.kind).map(|h| (c, h))
                        })
                    };
                    Act::Running(engine)
                }
            }
        };
        match act {
            Act::Nothing => {}
            Act::Queued(info) => {
                s.complete(&info, row.attempt, End::Cancelled).await;
            }
            Act::Running(engine) => {
                let not_ending: Guard = |a| !a.completing;
                s.apply(
                    id.as_str(),
                    &scope,
                    Change::to(Substatus::Cancelling),
                    Some(not_ending),
                )
                .await;
                if let Some((ctx, handler)) = engine {
                    handler.cancel_in_engine(&ctx).await;
                }
            }
        }
        let row = record::get(scope.db(), id.as_str())
            .await
            .map_err(|e| state_unavailable(&e, trace_id))?;
        current(row)
    }

    /// `job.cancel` of an `interrupted_unknown` job ([`Jobs::cancel`]): the final state is
    /// written first, so of two cancels only one runs the completions.
    async fn resolve_unknown(
        &self,
        caller: &JobCaller,
        scope: &Scope,
        row: JobRow,
    ) -> Result<JobSummary, ErrorBody> {
        let s = &self.shared;
        if caller.caller.is_agent() {
            return Err(ErrorBody::new(
                &codes::CONFIRM_UNAVAILABLE,
                format!(
                    "Job {} may or may not have run (interrupted_unknown); only you can resolve it. Cancel it from the LILITH app.",
                    row.job_id
                ),
                caller.trace_id.clone(),
            ));
        }
        let mut c = Change::finished(JobStatus::Cancelled);
        c.error = Some(None);
        c.finished_utc = Some(s.now());
        let resolved = s.apply(&row.job_id, scope, c, None).await;
        if resolved.is_some()
            && let Some(mut ctx) = s.ctx_from_row(&row, scope).await
        {
            tracing::info!(job_id = %row.job_id, "an interrupted_unknown job is resolved: cancelled");
            // The windows it reported, when this core run saw them.
            if let Some(windows) = lock(&s.unknown_windows).remove(&row.job_id) {
                ctx.windows = windows;
            }
            let error = ErrorBody::new(
                &RESOLVED_UNKNOWN,
                "You resolved the job, which may or may not have run.",
                &row.trace_id,
            );
            s.run_completions(&ctx, &Outcome::Error { error }, None)
                .await;
        }
        let after = record::get(scope.db(), &row.job_id)
            .await
            .map_err(|e| state_unavailable(&e, &caller.trace_id))?;
        after
            .map(|r| s.summary(&r))
            .ok_or_else(|| job_unknown(&row.job_id, &caller.trace_id))
    }

    /// The tool call that made failed or cancelled job `id` of `caller`'s scope, and the job's
    /// project, for `job.retry` to dispatch again (CORE-146). Never an `interrupted_unknown`
    /// job; for an agent, never a job that was re-run automatically already (CORE-128: the
    /// re-run is the retry).
    ///
    /// # Errors
    /// `job.unknown`; `job.not_retryable` for any other state, a job no tool call made, or an
    /// agent's retry of a re-run job (its `data.rerun` names the re-run); `state.unavailable`.
    pub async fn retry_origin(
        &self,
        caller: &JobCaller,
        id: &JobId,
    ) -> Result<RetryPlan, ErrorBody> {
        let s = &self.shared;
        let trace_id = &caller.trace_id;
        let scope = s.scope_of(caller);
        s.ensure_recovered(&scope)
            .await
            .map_err(|e| state_unavailable(&e, trace_id))?;
        let row = record::get(scope.db(), id.as_str())
            .await
            .map_err(|e| state_unavailable(&e, trace_id))?
            .ok_or_else(|| job_unknown(id.as_str(), trace_id))?;
        let not_retryable =
            |why: String| ErrorBody::new(&codes::JOB_NOT_RETRYABLE, why, trace_id.clone());
        if !matches!(row.status, JobStatus::Failed | JobStatus::Cancelled) {
            return Err(not_retryable(format!(
                "Job {id} is {}; only a failed or cancelled job can be retried.",
                row.substatus
                    .map_or_else(|| row.status.wire().to_string(), |s| s.wire())
            )));
        }
        // Ruling P3-R21: an agent's retry of paid or hosted work that may have run
        // (`interrupted_with_side_effects` below) needs your confirmation; the dispatcher makes
        // it `pending_confirmation`. An `interrupted_unknown` job is retried by no one (above):
        // it is resolved first. From plan 4a only the newest attempt is retried (Appendix G):
        // a job another job retried already (a `job.retry`, a batch retry or the automatic
        // re-run) is never retried again, by anyone; only the same call, with the same
        // idempotency key, gets back the job it made.
        if let Some((newer, scope_of, key)) = record::retried_by(scope.db(), id.as_str())
            .await
            .map_err(|e| state_unavailable(&e, trace_id))?
        {
            let same_call = caller.idem_key.is_some()
                && key == caller.idem_key
                && scope_of.as_deref() == Some(caller.idem_scope.as_str());
            if !same_call {
                let mut error = not_retryable(format!(
                    "Job {id} was already retried as {newer}; follow or retry that job instead."
                ));
                error.data = Some(json!({ "rerun": newer }));
                return Err(error);
            }
        }
        let origin = row.origin.ok_or_else(|| {
            not_retryable(if row.kind == RESTORE_KIND {
                "That job is a restore, and LILITH keeps no copy of what it restores or where; \
                 start the restore again."
                    .to_string()
            } else {
                format!(
                    "Job {id} was not started by a tool call, so there is nothing to run again."
                )
            })
        })?;
        Ok(RetryPlan {
            origin,
            project: row.project,
            interrupted_with_side_effects: row.external_side_effects
                && row.substatus == Some(Substatus::Interrupted),
        })
    }

    /// `job.move` (CORE-160; Appendix G): job `id` of `caller`'s scope goes to the front
    /// (`next`: one below the lowest `order_key`) or the back (`last`: one above the highest)
    /// of the queued jobs of its lane and class. Only a job waiting its turn moves (`waiting`,
    /// `waiting_for_vram` or `queue_paused`); a move never changes its class, never touches a
    /// prompt in the engine, and is no overtake (CORE-124). Its summary is published; no jobs
    /// log line is written (it is no state change).
    ///
    /// # Errors
    /// `job.unknown`; `job.not_queued` for any other job; `state.unavailable`.
    pub async fn move_job(
        &self,
        caller: &JobCaller,
        id: &JobId,
        to: MoveTo,
    ) -> Result<JobSummary, ErrorBody> {
        let s = &self.shared;
        let trace_id = &caller.trace_id;
        let scope = s.scope_of(caller);
        s.ensure_recovered(&scope)
            .await
            .map_err(|e| state_unavailable(&e, trace_id))?;
        let row = record::get(scope.db(), id.as_str())
            .await
            .map_err(|e| state_unavailable(&e, trace_id))?
            .ok_or_else(|| job_unknown(id.as_str(), trace_id))?;
        let not_queued = || {
            ErrorBody::new(
                &codes::JOB_NOT_QUEUED,
                codes::JOB_NOT_QUEUED_MESSAGE,
                trace_id.clone(),
            )
        };
        if !never_ran(row.substatus) || row.status != JobStatus::Queued {
            return Err(not_queued());
        }
        let lock = s.job_lock(id.as_str());
        let _serial = lock.lock().await;
        let key = {
            let mut q = s.queue();
            let Some(a) = q.jobs.get(id.as_str()) else {
                return Err(not_queued());
            };
            if a.running || a.completing || a.cancelling {
                return Err(not_queued());
            }
            let (lane, class) = (a.info.spec.lane, a.info.spec.priority);
            let keys = q
                .jobs
                .values()
                .filter(|o| {
                    !o.running
                        && !o.completing
                        && o.info.spec.lane == lane
                        && o.info.spec.priority == class
                })
                .map(|o| o.order_key);
            let key = match to {
                MoveTo::Next => keys.min().map_or(0, |k| k.saturating_sub(1)),
                MoveTo::Last => keys.max().map_or(0, |k| k.saturating_add(1)),
            };
            if let Some(a) = q.jobs.get_mut(id.as_str()) {
                a.order_key = key;
            }
            // A job submitted later still goes after one moved last.
            q.last_order = q.last_order.max(key);
            key
        };
        let c = Change {
            order_key: Some(key),
            ..Change::default()
        };
        s.keep_order_mark(key).await;
        let (_, moved) = record::update(scope.db(), id.as_str(), c, s.now())
            .await
            .map_err(|e| state_unavailable(&e, trace_id))?
            .ok_or_else(not_queued)?;
        drop(_serial);
        tracing::info!(job_id = %id, to = ?to, order_key = key, "a queued job moved in its class");
        s.announce_live(id.as_str(), &scope).await;
        s.pump();
        Ok(s.summary(&moved))
    }

    /// `job.cancel` with any of its selectors (Appendix G): one job (as [`Jobs::cancel`]),
    /// `ids` (1–500, every one of them first checked to exist), every job of a batch, or
    /// every unfinished job whose idempotency scope names the caller's kind (for a `ui:*`
    /// caller, the same app). Each is cancelled as [`Jobs::cancel`] cancels it; an
    /// `interrupted_unknown` job an agent may not resolve is returned as it is. The jobs, in
    /// the order they were named, or by `seq`.
    ///
    /// # Errors
    /// `params.invalid` for an empty or too long `ids`; `job.unknown` for an id or a batch
    /// this scope doesn't have; `state.unavailable`.
    pub async fn cancel_selected(
        &self,
        caller: &JobCaller,
        sel: CancelSelector,
    ) -> Result<Vec<JobSummary>, ErrorBody> {
        let s = &self.shared;
        let trace_id = &caller.trace_id;
        let scope = s.scope_of(caller);
        s.ensure_recovered(&scope)
            .await
            .map_err(|e| state_unavailable(&e, trace_id))?;
        let ids: Vec<JobId> = match sel {
            CancelSelector::One(id) => return Ok(vec![self.cancel(caller, &id).await?]),
            CancelSelector::Ids(ids) => {
                if ids.is_empty() || ids.len() > MAX_CANCEL_IDS {
                    return Err(params_invalid(
                        format!("ids holds 1–{MAX_CANCEL_IDS} job ids, not {}", ids.len()),
                        trace_id,
                    ));
                }
                for id in &ids {
                    record::get(scope.db(), id.as_str())
                        .await
                        .map_err(|e| state_unavailable(&e, trace_id))?
                        .ok_or_else(|| job_unknown(id.as_str(), trace_id))?;
                }
                ids
            }
            CancelSelector::Batch(batch_id) => {
                let rows = record::batch(scope.db(), &batch_id)
                    .await
                    .map_err(|e| state_unavailable(&e, trace_id))?;
                if rows.is_empty() {
                    return Err(ErrorBody::new(
                        &codes::JOB_UNKNOWN,
                        format!("There is no batch {batch_id:?} here."),
                        trace_id.clone(),
                    ));
                }
                rows.into_iter().map(|r| JobId(r.job_id)).collect()
            }
            CancelSelector::AllMine => {
                let mine = format!("{}|", caller.caller);
                record::open_rows(scope.db())
                    .await
                    .map_err(|e| state_unavailable(&e, trace_id))?
                    .into_iter()
                    .filter(|r| {
                        // The core's own jobs are nobody's to cancel this way.
                        !cores_own(r)
                            && r.idem_scope
                                .as_deref()
                                .is_some_and(|x| x.starts_with(&mine))
                    })
                    .map(|r| JobId(r.job_id))
                    .collect()
            }
        };
        let mut jobs = Vec::with_capacity(ids.len());
        for id in &ids {
            match self.cancel(caller, id).await {
                Ok(job) => jobs.push(job),
                // An `interrupted_unknown` job is the person's to resolve: it stays as it is.
                Err(e) if e.code == codes::CONFIRM_UNAVAILABLE.code => {
                    jobs.push(self.get(caller, id).await?);
                }
                Err(e) => return Err(e),
            }
        }
        Ok(jobs)
    }

    /// `job.retry {batch_id}` (Appendix G; P4a-R41): for each job of the batch, by index, then
    /// by attempt, `retry` runs `job.retry {job_id}`'s rules for it (the tool call that made
    /// it, again). So only the newest attempt at each index that `failed` (`interrupted`
    /// included) or was `cancelled` is retried, once; every other job is in `refused` with
    /// its reason (an attempt a later one retried, a newest attempt that succeeded or hasn't
    /// ended, one `job.retry {job_id}` refuses). A second call creates nothing new for the
    /// jobs the first retried. The retries keep their `batch_id` and `index`.
    ///
    /// # Errors
    /// `job.unknown` for a batch this scope doesn't have; `state.unavailable`.
    pub async fn retry_batch<'a>(
        &'a self,
        caller: &'a JobCaller,
        batch_id: &'a str,
        retry: impl Fn(JobId) -> JobFuture<'a, Result<JobSummary, ErrorBody>>,
    ) -> Result<RetryBatch, ErrorBody> {
        let s = &self.shared;
        let trace_id = &caller.trace_id;
        let scope = s.scope_of(caller);
        s.ensure_recovered(&scope)
            .await
            .map_err(|e| state_unavailable(&e, trace_id))?;
        let rows = record::batch(scope.db(), batch_id)
            .await
            .map_err(|e| state_unavailable(&e, trace_id))?;
        if rows.is_empty() {
            return Err(ErrorBody::new(
                &codes::JOB_UNKNOWN,
                format!("There is no batch {batch_id:?} here."),
                trace_id.clone(),
            ));
        }
        let mut out = RetryBatch {
            retried: Vec::new(),
            refused: Vec::new(),
        };
        for row in rows {
            match retry(JobId(row.job_id.clone())).await {
                Ok(job) => out.retried.push(RetriedJob {
                    job,
                    retry_of: row.job_id,
                }),
                Err(error) => out.refused.push(RefusedJob {
                    job_id: row.job_id,
                    error,
                }),
            }
        }
        Ok(out)
    }

    /// Pause GPU work (CORE-160; P4a-R5): `why` is added to `lane`'s reasons, so the lane
    /// dispatches no job of a class the reason's scope covers, and each such queued job shows
    /// `queue_paused`; the prompt executing is never interrupted. A suite prompt of the lane
    /// still pending in its engine is withdrawn ([`Withdraw`]): only while the engine lists it
    /// pending, never one with external side effects; the fail point `jobs.after_withdraw`
    /// fires after the withdrawal's answer and before the row changes (Appendix G). The lane's
    /// state is published on `jobs` as `{kind: "queue", state}`.
    pub async fn pause(&self, lane: Lane, why: PauseReason) -> QueueState {
        let s = &self.shared;
        let withdraw: Vec<String> = {
            let mut q = s.queue();
            let li = lane.index();
            if !q.lanes[li].reasons.contains(&why) {
                if q.lanes[li].reasons.is_empty() {
                    q.lanes[li].paused_since_utc = Some(s.now());
                }
                q.lanes[li].reasons.push(why);
            }
            let Queue { jobs, lanes, .. } = &mut *q;
            let running = lanes[li].running.clone();
            running
                .into_iter()
                .filter(|id| {
                    jobs.get_mut(id).is_some_and(|a| {
                        let eligible = a.withdrawable() && why.scope().covers(a.info.spec.priority);
                        if eligible {
                            a.withdrawal = Withdrawal::Deciding;
                        }
                        eligible
                    })
                })
                .collect()
        };
        tracing::info!(lane = lane.wire(), reason = why.wire(), "a lane is paused");
        s.pump();
        s.publish_queue(lane);
        // The pause answers at once: each withdrawal asks ComfyUI on its own, and the lane's
        // state is published again once it is decided.
        for id in withdraw {
            let s = s.clone();
            tokio::spawn(async move {
                s.withdraw_one(&id, None).await;
                s.publish_queue(lane);
            });
        }
        self.queue_state(lane)
    }

    /// Ends `why` of `lane`'s pause (P4a-R5: an automatic resume never removes your own
    /// pause); `manual` also releases the lane's jobs a restart holds (P4a-R41). A released job
    /// still waits while another reason covers it. The lane's state is published.
    pub async fn resume(&self, lane: Lane, why: PauseReason) -> QueueState {
        let s = &self.shared;
        {
            let mut q = s.queue();
            let li = lane.index();
            q.lanes[li].reasons.retain(|r| *r != why);
            if q.lanes[li].reasons.is_empty() {
                q.lanes[li].withdrawn = 0;
                q.lanes[li].paused_since_utc = None;
            }
            if why == PauseReason::Manual {
                Shared::release_held(&mut q, lane);
            }
        }
        tracing::info!(
            lane = lane.wire(),
            reason = why.wire(),
            "a lane's pause reason ends"
        );
        s.pump();
        s.publish_queue(lane);
        self.queue_state(lane)
    }

    /// `app/queue.resume {held_only: true}` (P4a-R41): releases `lane`'s jobs a restart holds
    /// and removes no reason, so your own pause stays. The lane's state is published.
    pub async fn release_restart_held(&self, lane: Lane) -> QueueState {
        let s = &self.shared;
        Shared::release_held(&mut s.queue(), lane);
        tracing::info!(
            lane = lane.wire(),
            "a lane's jobs held by a restart are released"
        );
        s.pump();
        s.publish_queue(lane);
        self.queue_state(lane)
    }

    /// `lane`'s pause now (Appendix G `QueueState`).
    pub fn queue_state(&self, lane: Lane) -> QueueState {
        self.shared.queue_state(lane)
    }

    /// The queued jobs held now by a lane's pause or a restart (`queue_paused`), in id order,
    /// each with when its hold began (Unix seconds): the later of when it last began to wait
    /// (queued, or put back by a preemption or a withdrawal) and when the hold began (the
    /// lane's pause, or the restart hold's `queue_paused` write, kept in the row across a
    /// restart). A job running is never held. What the `job_held` detector reads (QA-109); it
    /// only reads the queue.
    pub fn held_jobs(&self) -> Vec<(String, i64)> {
        self.shared.held_jobs()
    }

    /// The jobs of batch `batch_id`, narrowly ([`super::BatchJob`]), by index, from whichever
    /// writable database holds it (a batch id is unique across the suite): every attempt,
    /// retries included. Empty when no open database has it, or one can't be read (logged).
    /// The notifier reads a batch's end here (APP-146).
    pub async fn batch_jobs(&self, batch_id: &str) -> Vec<super::BatchJob> {
        for (_, db) in self.shared.states.writable_dbs() {
            match record::batch_brief(&db, batch_id).await {
                Ok(rows) if rows.is_empty() => {}
                Ok(rows) => return rows,
                Err(e) => {
                    tracing::info!(batch_id, error = %e, "a batch's jobs could not be read");
                }
            }
        }
        Vec::new()
    }

    /// Calls `hook` with each job this core runs as it ends, before its final row is written,
    /// so a reader of that row knows the hook ran. It must not block.
    pub fn set_end_hook(&self, hook: JobEndHook) {
        *self
            .shared
            .end_hook
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(hook);
    }

    /// Whether a job of batch `batch_id` is in this core's queue at all, recording its end
    /// included.
    pub fn batch_in_queue(&self, batch_id: &str) -> bool {
        self.shared
            .queue()
            .jobs
            .values()
            .any(|a| a.info.batch.0 == batch_id)
    }

    /// Whether a job of batch `batch_id` is still in this core's queue and not yet recording
    /// its end (queued, running or held): its batch hasn't ended yet. A job recording its end
    /// may still lack its final state; the batch's rows say.
    pub fn batch_live(&self, batch_id: &str) -> bool {
        self.shared
            .queue()
            .jobs
            .values()
            .any(|a| a.info.batch.0 == batch_id && !a.completing)
    }

    /// The batches, in every writable database, with a job that finished at `since_utc`
    /// (Unix seconds) or later: what the notifier checks again after it missed events.
    pub async fn batches_finished_since(&self, since_utc: i64) -> Vec<String> {
        let mut out = Vec::new();
        for (_, db) in self.shared.states.writable_dbs() {
            match record::batches_finished_since(&db, since_utc).await {
                Ok(found) => out.extend(found),
                Err(e) => tracing::info!(error = %e, "the finished batches could not be read"),
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// Changes whenever a job's state changes or a job leaves the queue: a watcher re-reads
    /// what it needs then (keep-awake reads [`Jobs::any_running`]).
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.shared.changed.subscribe()
    }

    /// Sets the phase of job `id` as [`super::JobCtx::set_phase`] does, only while it is still
    /// queued (not yet dispatched), so it can't overwrite the phase its run sets: a handler's
    /// note on a job that hasn't started (the integrity pass's waiting run).
    pub(crate) fn set_phase_if_queued(&self, id: &JobId, phase: &str) {
        self.shared
            .set_phase_where(id, phase, |a| !a.running && !a.completing);
    }

    /// Whether a job of `lane` is `running` now (ARCH-127): an attempt of it is under way and
    /// its row's status is `running`. A job whose outcome is unknown (`interrupted_unknown`)
    /// waits for you, not for the GPU, so it doesn't count.
    pub fn any_running(&self, lane: Lane) -> bool {
        self.shared.queue().jobs.values().any(|a| {
            a.info.spec.lane == lane
                && a.running
                && a.substatus.is_some_and(|s| {
                    s.status() == JobStatus::Running && s != Substatus::InterruptedUnknown
                })
        })
    }

    /// Who withdraws a pending prompt of `engine` (CORE-160): the engines set ComfyUI's.
    pub fn set_withdraw(&self, engine: EngineKind, w: Arc<dyn Withdraw>) {
        self.shared
            .withdrawers
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(engine, w);
    }

    /// The stall rule's time (ARCH-072; default [`STALL_AFTER`]).
    pub fn set_stall_after(&self, d: Duration) {
        *self
            .shared
            .stall_after
            .write()
            .unwrap_or_else(PoisonError::into_inner) = d;
    }

    /// Checks the stall rule now ([`Jobs::spawn_stall_check`] does every 5 s).
    pub fn check_unresponsive(&self) {
        self.shared.check_unresponsive();
    }

    /// Checks the stall rule every [`STALL_CHECK_EVERY`] until `stop` (P4a-R33), on the
    /// current runtime.
    pub fn spawn_stall_check(self: &Arc<Self>, stop: CancellationToken) {
        let jobs = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(STALL_CHECK_EVERY);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    () = stop.cancelled() => return,
                    _ = tick.tick() => {}
                }
                match jobs.upgrade() {
                    Some(jobs) => jobs.check_unresponsive(),
                    None => return,
                }
            }
        });
    }

    /// The startup recovery of the suite scope (ARCH-022), once per core: the jobs it marked
    /// (none on a later call). Every job of the scope without a final state that this core
    /// isn't running becomes `interrupted` (or `interrupted_unknown`, CORE-128); nothing
    /// re-runs.
    ///
    /// # Errors
    /// `state.unavailable`.
    pub async fn recover_suite(&self) -> Result<Vec<JobId>, ErrorBody> {
        let scope = Scope::Suite(self.shared.states.suite_db());
        self.shared
            .ensure_recovered(&scope)
            .await
            .map_err(|e| state_unavailable(&e, ""))
    }

    /// Recovers the workspace `open` once per core (as [`Jobs::recover_suite`], with its jobs
    /// log lines); later calls do nothing. Every job operation in a workspace runs it first.
    ///
    /// # Errors
    /// `state.unavailable`.
    pub async fn recover_workspace(&self, open: &Arc<OpenWorkspace>) -> Result<(), ErrorBody> {
        self.shared
            .ensure_recovered(&Scope::Workspace(open.clone()))
            .await
            .map(drop)
            .map_err(|e| state_unavailable(&e, ""))
    }

    /// Whether the core isn't idle for its jobs (ARCH-020): a job is queued, running or in its
    /// completions; once the core drains, only running jobs and completions count (ARCH-021).
    pub fn busy(&self) -> bool {
        let draining = self.shared.draining();
        let q = self.shared.queue();
        if draining {
            q.jobs.values().any(|a| a.running || a.completing)
        } else {
            // A job a restart holds waits for you, maybe for long: it doesn't keep the core
            // up (the next start holds it again, P4a-R41).
            q.jobs
                .values()
                .any(|a| !a.restart_held || a.running || a.completing)
        }
    }

    /// Whether stopping the core now would stop a job (ARCH-023): one is queued, running or in
    /// its completions, as [`Jobs::busy`] counts them before a drain, other than the core's own
    /// (`comfy.inventory`, submitted again each time ComfyUI is ready).
    pub fn has_work(&self) -> bool {
        self.shared.queue().jobs.values().any(|a| {
            let cores_own = a
                .info
                .started_by
                .as_ref()
                .is_some_and(|s| s.surface == Surface::Core);
            !cores_own && (!a.restart_held || a.running || a.completing)
        })
    }

    /// The suite `state.db`: the engines keep their caches in it (the ComfyUI client's id,
    /// its uploads and model hashes, Appendix F).
    pub fn suite_state(&self) -> Arc<StateDb> {
        self.shared.states.suite_db()
    }

    /// The engine ids of the jobs taken up again from an earlier core run (ruling P3-R21): the
    /// engines count their prompts as the suite's.
    pub fn adopted_engine_ids(&self) -> HashSet<String> {
        lock(&self.shared.adopted).clone()
    }

    /// Whether `engine_id` is the `external_id` of a job not yet final, in the suite's scope
    /// or an open workspace's: a prompt of an earlier core run that no recovery has taken up
    /// yet is still the suite's. A database that can't be read answers `false`.
    pub async fn is_open_job_engine_id(&self, engine_id: &str) -> bool {
        let mut dbs = vec![self.shared.states.suite_db()];
        dbs.extend(
            self.shared
                .hub
                .opened()
                .into_iter()
                .map(|w| w.state.clone()),
        );
        for db in dbs {
            let id = engine_id.to_string();
            let found = db
                .call(move |conn| {
                    conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM jobs WHERE external_id = ?1 \
                         AND status IN ('queued', 'running'))",
                        [&id],
                        |r| r.get::<_, bool>(0),
                    )
                    .map_err(|e| StateError::Io(e.to_string()))
                })
                .await;
            if found.unwrap_or(false) {
                return true;
            }
        }
        false
    }

    /// A new id `<prefix>_<16 hex>` from the core's id source: the call and trace ids of a job
    /// the core submits itself (`comfy.inventory`), with no tool call.
    pub fn mint_id(&self, prefix: &str) -> String {
        self.shared.ids.id(prefix)
    }

    /// The `PersistInterrupted` shutdown step (ARCH-021 step 3).
    pub fn persist_interrupted_step(&self) -> Arc<dyn ShutdownStep> {
        Arc::new(PersistInterrupted(self.shared.clone()))
    }
}

impl IdleBlocker for Jobs {
    fn name(&self) -> &'static str {
        "jobs"
    }

    fn busy(&self) -> bool {
        Jobs::busy(self)
    }

    fn has_work(&self) -> bool {
        Jobs::has_work(self)
    }
}

/// [`Jobs::persist_interrupted_step`].
struct PersistInterrupted(Arc<Shared>);

impl ShutdownStep for PersistInterrupted {
    fn phase(&self) -> ShutdownPhase {
        ShutdownPhase::PersistInterrupted
    }

    fn name(&self) -> &'static str {
        "jobs.persist_interrupted"
    }

    fn run(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(self.0.persist_interrupted())
    }
}

/// The `job:<id>` snapshot: the job's summary, from the scope that holds it (a job this core
/// runs, else the suite `state.db`, else a workspace the hub has open; a snapshot never opens
/// one), or `{"error": …}`.
struct JobSnapshots(Weak<Shared>);

impl SnapshotProvider for JobSnapshots {
    fn snapshot<'a>(
        &'a self,
        topic: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Value> + Send + 'a>> {
        Box::pin(async move {
            let id = topic.strip_prefix("job:").unwrap_or(topic);
            let unknown = || json!({"error": job_unknown(id, "")});
            let Some(s) = self.0.upgrade() else {
                return unknown();
            };
            let mine = s.queue().jobs.get(id).map(|a| a.info.scope.clone());
            let mut scopes = Vec::new();
            if let Some(scope) = mine {
                scopes.push(scope);
            }
            scopes.push(Scope::Suite(s.states.suite_db()));
            scopes.extend(s.hub.opened().into_iter().map(Scope::Workspace));
            for scope in scopes {
                if let Ok(Some(row)) = record::get(scope.db(), id).await {
                    return serde_json::to_value(s.summary(&row))
                        .expect("a job summary serialises");
                }
            }
            unknown()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lil_platform::fs::SystemProbe;
    use lil_testkit::{FakeClock, SeqIds, TestEnv};

    /// The restart hold (P4a-R41, CORE-120) takes a retry still waiting for the prompt of the job
    /// it re-runs (it posted nothing of its own), only without external side effects (such work
    /// stays your decision), and no other shape it didn't take before: never a job with an engine
    /// id of its own, a `submitting` job without both `retry_of` and `withdrawn_id`, a job in its
    /// engine or ending, a director task, or a job the core submitted itself.
    #[test] // spec: ARCH-022, CORE-160, CORE-120, CORE-128
    fn the_restart_hold_takes_a_retry_waiting_for_an_earlier_prompt_and_nothing_else_new() {
        let waiting = |change: &dyn Fn(&mut JobRow)| {
            let mut r = record::tests::row("j_2");
            r.status = JobStatus::Queued;
            r.substatus = Some(Substatus::Submitting);
            r.retry_of = Some("j_1".into());
            r.withdrawn_id = Some("p_old".into());
            change(&mut r);
            holdable(&r)
        };
        assert!(waiting(&|_| {}));
        assert!(
            !waiting(&|r| r.external_side_effects = true),
            "external work stays your decision after a restart"
        );
        assert!(!waiting(&|r| r.external_id = Some("p_new".into())));
        assert!(!waiting(&|r| {
            r.external_side_effects = true;
            r.external_id = Some("p_new".into());
        }));
        assert!(!waiting(&|r| r.retry_of = None));
        assert!(!waiting(&|r| r.withdrawn_id = None));
        for s in [
            Substatus::QueuedInEngine,
            Substatus::Executing,
            Substatus::Ingesting,
            Substatus::Retrying { attempt: 1, of: 5 },
            Substatus::Cancelling,
            Substatus::InterruptedUnknown,
        ] {
            assert!(
                !waiting(&|r| {
                    r.status = s.status();
                    r.substatus = Some(s);
                }),
                "{}",
                s.wire()
            );
        }
        assert!(!waiting(&|r| r.kind = DIRECTOR_TASK_KIND.into()));
        assert!(!waiting(&|r| {
            r.started_by = Some(StartedBy {
                surface: Surface::Core,
                id: None,
                step: None,
            });
        }));
        // A plain `submitting` job, as before: not held.
        let mut plain = record::tests::row("j_3");
        plain.substatus = Some(Substatus::Submitting);
        assert!(!holdable(&plain));
    }

    /// Runs `t.hold` jobs until they are cancelled.
    struct Hold;

    impl JobHandler for Hold {
        fn kind(&self) -> &'static str {
            "t.hold"
        }

        fn run<'a>(
            &'a self,
            job: &'a JobCtx,
        ) -> super::super::JobFuture<'a, Result<JobDone, JobFailure>> {
            Box::pin(async move {
                let mut cancel = job.cancel.clone();
                let _ = cancel.wait_for(|c| *c).await;
                Err(JobFailure::Final(cancelled_error(&job.trace_id)))
            })
        }

        fn cancel_in_engine<'a>(&'a self, _job: &'a JobCtx) -> super::super::JobFuture<'a, ()> {
            Box::pin(std::future::ready(()))
        }
    }

    /// Logs `<job> <outcome code> <reservation>` for each completion.
    struct Ends(Arc<Mutex<Vec<String>>>);

    impl JobCompletion for Ends {
        fn completed<'a>(
            &'a self,
            job: &'a JobCtx,
            outcome: &'a Outcome<ToolOutput>,
            _done: Option<&'a JobDone>,
        ) -> super::super::JobFuture<'a, ()> {
            let code = match outcome {
                Outcome::Error { error } => error.code.clone(),
                _ => "ok".to_string(),
            };
            lock(&self.0).push(format!(
                "{} {code} {}",
                job.id,
                job.reservation.as_deref().unwrap_or("-")
            ));
            Box::pin(std::future::ready(()))
        }
    }

    fn caller(reservation: Option<&str>) -> JobCaller {
        JobCaller {
            caller: lil_protocol::CallerKind::Cli,
            idem_scope: "cli|none".into(),
            workspace: None,
            trace_id: "t_unit".into(),
            idem_key: None,
            call_id: "c_0000000000000001".into(),
            reservation: reservation.map(str::to_string),
            submitted: Arc::new(super::super::SubmittedSlot::new()),
            origin: None,
            retry_of: None,
        }
    }

    fn hold() -> JobSpec {
        JobSpec {
            kind: "t.hold",
            lane: Lane::Cpu,
            priority: Priority::Agent,
            module: "test".into(),
            args: json!({}),
            project: None,
            asset_id: None,
            doc_id: None,
            expected_secs: 10,
            expected_output_bytes: 0,
            vram_need_mib: None,
            engine: None,
            group: None,
            external_side_effects: false,
        }
    }

    /// `jobs.list` reads its rows without their arguments, in both orders, and a queue-order page
    /// reads at most `limit + 1` rows, whatever the queue holds.
    #[tokio::test(start_paused = true)] // spec: CORE-146, ARCH-025
    async fn a_list_reads_brief_rows_and_a_queue_page_only_its_own() {
        let env = TestEnv::new();
        let states = Arc::new(StateRegistry::open(&env.env, Arc::new(|_: &str| {})).unwrap());
        let clock: Arc<dyn Clock> = FakeClock::new();
        let events = Arc::new(EventBus::new(clock.clone()));
        let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
        let hub = WorkspaceHub::new(
            env.env.clone(),
            states.clone(),
            events.clone(),
            clock.clone(),
            ids.clone(),
            FailPoints::none(),
            Arc::new(SystemProbe),
            Default::default(),
        );
        let jobs = Jobs::new(states.clone(), hub, events, clock, ids, FailPoints::none());
        jobs.register(Arc::new(Hold));
        for _ in 0..8 {
            jobs.submit(&caller(None), hold()).await.unwrap();
        }
        let db = std::ptr::from_ref(&*states.suite_db()) as usize;
        let reads = || -> Vec<(bool, usize)> {
            let mut all = record::ROW_READS
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let mine = all
                .iter()
                .filter(|(at, _, _)| *at == db)
                .map(|(_, full, rows)| (*full, *rows))
                .collect();
            all.retain(|(at, _, _)| *at != db);
            mine
        };
        reads();
        let queue = JobFilter {
            order: Some(ListOrder::Queue),
            limit: Some(2),
            ..JobFilter::default()
        };
        let (page, next) = jobs.list(&caller(None), queue).await.unwrap();
        assert_eq!(page.len(), 2);
        assert!(next.is_some());
        let read = reads();
        assert!(read.iter().all(|(full, _)| !full), "{read:?}");
        assert!(
            read.iter().map(|(_, rows)| rows).sum::<usize>() <= 3,
            "{read:?}"
        );
        let newest = JobFilter {
            limit: Some(2),
            ..JobFilter::default()
        };
        jobs.list(&caller(None), newest).await.unwrap();
        let read = reads();
        assert_eq!(read, [(false, 3)]);
        // The jobs' tasks still hold the state registry, so the folder can go only once the
        // databases are closed: the close joins each database's thread, whatever still holds
        // the registry. The shutdown step before it only mirrors the core's stop.
        jobs.persist_interrupted_step().run().await;
        drop(jobs);
        tokio::task::spawn_blocking(move || states.close())
            .await
            .unwrap();
        assert_eq!(env.close(), Ok(()), "the test's folder was left behind");
    }

    /// A cancel of a queued job that races the shutdown step (its end has begun when the step
    /// closes the queue) still ends the job at once as cancelled, with its completions releasing
    /// the reservation; the step doesn't wait out its grace for it.
    #[tokio::test(start_paused = true)] // spec: ARCH-021, CORE-088, CORE-146
    async fn a_queued_cancel_that_races_the_shutdown_step_ends_at_once() {
        let env = TestEnv::new();
        let states = Arc::new(StateRegistry::open(&env.env, Arc::new(|_: &str| {})).unwrap());
        let clock: Arc<dyn Clock> = FakeClock::new();
        let events = Arc::new(EventBus::new(clock.clone()));
        let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
        let hub = WorkspaceHub::new(
            env.env.clone(),
            states.clone(),
            events.clone(),
            clock.clone(),
            ids.clone(),
            FailPoints::none(),
            Arc::new(SystemProbe),
            Default::default(),
        );
        let jobs = Jobs::new(states.clone(), hub, events, clock, ids, FailPoints::none());
        jobs.register(Arc::new(Hold));
        let log = Arc::new(Mutex::new(Vec::new()));
        jobs.add_completion(Arc::new(Ends(log.clone())));
        let running = jobs.submit(&caller(None), hold()).await.unwrap();
        let queued = jobs.submit(&caller(Some("rv_q")), hold()).await.unwrap();
        let shared = jobs.shared.clone();
        while !shared
            .queue()
            .jobs
            .get(&running.job_id)
            .is_some_and(|a| a.running)
        {
            tokio::task::yield_now().await;
        }
        // `job.cancel` has begun the queued job's end (under the queue's lock) ...
        let info = {
            let mut q = shared.queue();
            let a = q.jobs.get_mut(&queued.job_id).unwrap();
            assert!(!a.running);
            a.completing = true;
            a.info.clone()
        };
        // ... the shutdown step closes the queue meanwhile ...
        let step = {
            let shared = shared.clone();
            tokio::spawn(async move { shared.persist_interrupted().await })
        };
        while !shared.queue().closed {
            tokio::task::yield_now().await;
        }
        // ... and the cancel goes on. The state database is a real thread, so while this task
        // waits on it the runtime would idle, and a paused clock auto-advances when it idles:
        // the step's 2 s grace would then expire at once. A task that never idles keeps the
        // clock where it is, so `begun.elapsed()` below can only move if the step really waits.
        let keep_clock = tokio::spawn(async {
            loop {
                tokio::task::yield_now().await;
            }
        });
        let begun = tokio::time::Instant::now();
        shared.complete(&info, 1, End::Cancelled).await;
        step.await.unwrap();
        keep_clock.abort();
        assert_eq!(
            begun.elapsed(),
            Duration::ZERO,
            "the step didn't wait out its grace"
        );
        let row = record::get(&states.suite_db(), &queued.job_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.status, JobStatus::Cancelled);
        assert!(
            lock(&log).contains(&format!("{} job.cancelled rv_q", queued.job_id)),
            "{:?}",
            lock(&log)
        );
        drop(jobs);
        tokio::task::spawn_blocking(move || states.close())
            .await
            .unwrap();
    }

    #[test] // spec: Appendix G (jobs.list since)
    fn since_takes_z_or_an_offset() {
        let z = parse_rfc3339_ms("2026-10-24T10:00:00Z").unwrap();
        assert_eq!(parse_rfc3339_ms("2026-10-24T12:00:00+02:00"), Some(z));
        assert_eq!(parse_rfc3339_ms("2026-10-24T07:30:00-02:30"), Some(z));
        assert_eq!(
            parse_rfc3339_ms("2026-10-24T10:00:00.250+00:00"),
            Some(z + 250)
        );
        for bad in [
            "2026-10-24T10:00:00",
            "2026-10-24T10:00:00+0200",
            "2026-10-24T10:00:00+24:00",
            "x",
        ] {
            assert_eq!(parse_rfc3339_ms(bad), None, "{bad}");
        }
    }
}
