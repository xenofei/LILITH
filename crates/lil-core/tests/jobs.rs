//! The `jobs` module in process (ARCH-020–022, ARCH-034, ARCH-118, CORE-009, CORE-015–016,
//! CORE-117, CORE-121, CORE-124, CORE-125, CORE-128, CORE-146, AI-113): records, lanes and the
//! suite-held queue, retries, recovery, cancel and retry, completions, and the lifecycle hooks.
//!
//! Most tests run on a paused runtime: tokio's clock moves only to the next timer while every
//! task waits, so a job's backoff is measured exactly. They wait for what they need through
//! the `jobs` topic and the test handler's own signals, never through a timer of their own
//! (a timer of the test would let the paused clock jump past the job's). The tests that open a
//! workspace (whose watcher has timers of its own) run in real time; their only time limits
//! are failure deadlines (QA-031).
//!
//! The tests lie in `jobs/`, one file per subject. This file holds the fixture and the
//! helpers that more than one of them uses.
#![allow(
    clippy::result_large_err,
    reason = "JobFailure holds the wire ErrorBody, as in lil-core itself"
)]

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lil_core::events::EventBus;
use lil_core::jobs::record::{self, JobRow};
use lil_core::jobs::{
    EngineKind, JobCaller, JobCompletion, JobCtx, JobDone, JobFailure, JobFilter, JobFuture,
    JobHandler, JobId, JobOrigin, JobSpec, JobStatus, JobSummary, Jobs, Lane, ListOrder, MoveTo,
    PauseReason, Priority, Reservations, StatusSel, SubmittedSlot, Substatus, Surface,
    cancelled_error,
};
use lil_core::lifecycle::{DrainReason, Lifecycle};
use lil_core::pipeline::{RecordBranch, RecordPlan, start_candidate_run};
use lil_core::state::StateRegistry;
use lil_core::store::{CommitOp, FailPoints, ManifestEdit, Writer, WsPath};
use lil_core::workspace::{OpenWorkspace, WorkspaceHub, WorkspaceRef};
use lil_platform::fs::SystemProbe;
use lil_platform::{Clock, IdSource};
use lil_protocol::{CallerKind, ErrorBody, Outcome, ToolOutput, codes};
use lil_schema::Manifest;
use lil_testkit::{FakeClock, SeqIds, TestEnv};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

#[path = "jobs/estimates.rs"]
mod estimates;
#[path = "jobs/filters.rs"]
mod filters;
#[path = "jobs/lanes.rs"]
mod lanes;
#[path = "jobs/queue_controls.rs"]
mod queue_controls;
#[path = "jobs/records.rs"]
mod records;
#[path = "jobs/reruns.rs"]
mod reruns;
#[path = "jobs/retries.rs"]
mod retries;
#[path = "jobs/tools.rs"]
mod tools;

// ---------------------------------------------------------------------------------------------
// The test handler.
// ---------------------------------------------------------------------------------------------

/// One attempt the handler saw.
#[derive(Debug, Clone)]
struct Run {
    job: String,
    attempt: u32,
    at: tokio::time::Instant,
    trace_id: String,
    /// The job's row when the attempt began.
    status_at_start: JobStatus,
}

#[derive(Default)]
struct Seen {
    open_gates: HashSet<String>,
    runs: Vec<Run>,
    engine_cancels: Vec<String>,
}

/// Runs jobs of kind `t.job`. Arguments: `gate` (wait until [`TestHandler::open`] or a
/// cancel; `gate_self: true` gates on the job's own id), `on_cancel` (what a gated attempt
/// that sees its cancel returns: `unknown`, `interrupted`, else the cancelled error), `fail`
/// (`retryable` on attempts 1–2, `retryable_always`, `disk_full`, `unknown`, `interrupted`),
/// `record` (leave a candidate-run record plan, its manifest at `record_at` when given, with the
/// job's writer, or `Writer::Owner` with `record_as_owner: true`), `in_engine: true` (the attempt shows
/// `queued_in_engine` first), `external_id` (the engine id it persists first), `progress_on`
/// (a gate: once it opens, a gated attempt reports one progress), `structured` (an object
/// whose keys join the result's `structured`).
#[derive(Default)]
struct TestHandler {
    seen: Mutex<Seen>,
    changed: watch::Sender<u64>,
}

impl TestHandler {
    fn bump(&self) {
        self.changed.send_modify(|n| *n += 1);
    }

    fn open(&self, gate: &str) {
        self.seen
            .lock()
            .unwrap()
            .open_gates
            .insert(gate.to_string());
        self.bump();
    }

    fn runs(&self) -> Vec<Run> {
        self.seen.lock().unwrap().runs.clone()
    }

    fn started(&self) -> Vec<String> {
        self.runs().into_iter().map(|r| r.job).collect()
    }

    fn engine_cancels(&self) -> Vec<String> {
        self.seen.lock().unwrap().engine_cancels.clone()
    }

    /// Waits (no timer) until `f` holds for what the handler saw.
    async fn until(&self, f: impl Fn(&Seen) -> bool) {
        let mut rx = self.changed.subscribe();
        loop {
            if f(&self.seen.lock().unwrap()) {
                return;
            }
            rx.changed().await.unwrap();
        }
    }

    async fn until_started(&self, job: &str) {
        self.until(|s| s.runs.iter().any(|r| r.job == job)).await;
    }

    async fn attempt(&self, job: &JobCtx) -> Result<JobDone, JobFailure> {
        let row = record::get(&job.state, job.id.as_str())
            .await
            .unwrap()
            .unwrap();
        self.seen.lock().unwrap().runs.push(Run {
            job: job.id.to_string(),
            attempt: job.attempt,
            at: tokio::time::Instant::now(),
            trace_id: job.trace_id.clone(),
            status_at_start: row.status,
        });
        self.bump();
        let args = &job.spec.args;
        let error = |spec: &lil_protocol::CodeSpec| {
            ErrorBody::new(spec, "on purpose", job.trace_id.clone())
        };
        let interrupted = || JobFailure::Interrupted {
            error: error(&codes::COMFYUI_UNREACHABLE),
            salvaged: Vec::new(),
        };
        let gate = match args.get("gate").and_then(Value::as_str) {
            Some(gate) => Some(gate.to_string()),
            None => (args.get("gate_self") == Some(&json!(true))).then(|| job.id.to_string()),
        };
        if let Some(id) = args.get("external_id").and_then(Value::as_str) {
            job.set_external_id(id).await.unwrap();
        }
        if args.get("in_engine") == Some(&json!(true)) {
            job.set_substatus(Substatus::QueuedInEngine).await;
        }
        if let Some(gate) = gate {
            let mut changed = self.changed.subscribe();
            let mut cancel = job.cancel.clone();
            let progress_on = args.get("progress_on").and_then(Value::as_str);
            let mut reported = false;
            loop {
                if self.seen.lock().unwrap().open_gates.contains(&gate) {
                    break;
                }
                if !reported
                    && progress_on.is_some_and(|p| self.seen.lock().unwrap().open_gates.contains(p))
                {
                    reported = true;
                    job.progress(1, 2, None);
                }
                if *cancel.borrow() {
                    return Err(match args.get("on_cancel").and_then(Value::as_str) {
                        Some("unknown") => JobFailure::Unknown(error(&codes::STORE_IO)),
                        Some("interrupted") => interrupted(),
                        _ => JobFailure::Final(cancelled_error(&job.trace_id)),
                    });
                }
                tokio::select! {
                    _ = changed.changed() => {}
                    _ = cancel.changed() => {}
                }
            }
        }
        match args.get("fail").and_then(Value::as_str) {
            Some("retryable") if job.attempt <= 2 => {
                return Err(JobFailure::Retryable(error(&codes::STORE_IO)));
            }
            Some("retryable_always") => return Err(JobFailure::Retryable(error(&codes::STORE_IO))),
            Some("disk_full") => return Err(JobFailure::Final(error(&codes::STORE_DISK_FULL))),
            Some("unknown") => return Err(JobFailure::Unknown(error(&codes::STORE_IO))),
            Some("interrupted") => return Err(interrupted()),
            _ => {}
        }
        let record_at = args.get("record_at").and_then(Value::as_str);
        let writer = if args.get("record_as_owner") == Some(&Value::Bool(true)) {
            Writer::Owner
        } else {
            job.writer
        };
        let record = args
            .get("record")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            .then(|| record_plan(record_at, writer));
        let mut structured = json!({"ran": job.attempt});
        if let Some(Value::Object(extra)) = args.get("structured") {
            for (k, v) in extra {
                structured[k] = v.clone();
            }
        }
        let artifacts = args
            .get("artifacts")
            .map(|a| serde_json::from_value(a.clone()).expect("test artifacts are FileRefs"))
            .unwrap_or_default();
        Ok(JobDone {
            structured,
            artifacts,
            record,
            windows: Vec::new(),
            stopped: None,
            folders: Vec::new(),
        })
    }
}

impl JobHandler for TestHandler {
    fn kind(&self) -> &'static str {
        "t.job"
    }

    fn run<'a>(&'a self, job: &'a JobCtx) -> JobFuture<'a, Result<JobDone, JobFailure>> {
        Box::pin(self.attempt(job))
    }

    fn cancel_in_engine<'a>(&'a self, job: &'a JobCtx) -> JobFuture<'a, ()> {
        self.seen
            .lock()
            .unwrap()
            .engine_cancels
            .push(job.id.to_string());
        self.bump();
        Box::pin(std::future::ready(()))
    }
}

/// Runs director tasks (`assistant_task`, CORE-118) as [`TestHandler`] runs `t.job`: a restart
/// never holds them (ARCH-022 until the director plan).
struct Director(Arc<TestHandler>);

impl JobHandler for Director {
    fn kind(&self) -> &'static str {
        "assistant_task"
    }

    fn run<'a>(&'a self, job: &'a JobCtx) -> JobFuture<'a, Result<JobDone, JobFailure>> {
        Box::pin(self.0.attempt(job))
    }

    fn cancel_in_engine<'a>(&'a self, job: &'a JobCtx) -> JobFuture<'a, ()> {
        self.0.cancel_in_engine(job)
    }
}

/// A candidate run of a new asset `prop_jobrec` in `sketchbook`, with no output files, its
/// manifest at `at` (workspace-relative) when given; `writer` is the job's (`JobCtx::writer`).
fn record_plan(at: Option<&str>, writer: Writer) -> RecordPlan {
    let (project, asset, run_id) = ("sketchbook", "prop_jobrec", "r_20270115_0800");
    let manifest = WsPath::parse(&at.map_or_else(
        || format!("projects/{project}/assets/{asset}/{asset}.manifest.json"),
        str::to_string,
    ))
    .unwrap();
    let edit: ManifestEdit = Arc::new(move |m: &mut Manifest| {
        if m.get("asset_id").is_none() {
            *m = Manifest::new(
                project,
                asset,
                "image",
                "00000000-0000-4000-8000-0000000000aa",
            );
        }
        let Value::Object(run) = json!({
            "run_id": run_id,
            "path": format!("candidates/{run_id}/"),
            "status": "open",
            "files": [],
            "pinned": false,
        }) else {
            unreachable!()
        };
        start_candidate_run(
            m,
            run,
            &lil_schema::StatusBy::Cli,
            &lil_core::pipeline::actor_of(&lil_protocol::CallerKind::Cli),
            0,
        )
    });
    RecordPlan {
        branch: RecordBranch::CandidateRun {
            run_id: run_id.to_string(),
        },
        project: project.to_string(),
        asset_id: asset.to_string(),
        commit: CommitOp {
            outputs: Vec::new(),
            moved: Vec::new(),
            removed: Vec::new(),
            manifest: Some((manifest, edit)),
            job_line: None,
            progress: None,
            who: writer,
        },
        progress_entry: "a job's run".to_string(),
        refs: Vec::new(),
        version_guard: None,
        writer,
    }
}

/// A completion that logs its name and what the job ended as.
struct Logging {
    name: &'static str,
    log: Arc<Mutex<Vec<String>>>,
}

impl JobCompletion for Logging {
    fn completed<'a>(
        &'a self,
        job: &'a JobCtx,
        outcome: &'a Outcome<ToolOutput>,
        done: Option<&'a JobDone>,
    ) -> JobFuture<'a, ()> {
        let what = match outcome {
            Outcome::Ok(_) => "ok".to_string(),
            Outcome::Error { error } => error.code.clone(),
            Outcome::PendingConfirmation(_) => "pending".to_string(),
        };
        self.log.lock().unwrap().push(format!(
            "{} {} {what} done={}",
            self.name,
            job.id,
            done.is_some()
        ));
        Box::pin(std::future::ready(()))
    }
}

/// A completion that logs, for each job, the reservation it got, the outcome's code and
/// whether its cancel flag was set.
struct Reserving {
    log: Arc<Mutex<Ends>>,
}

impl JobCompletion for Reserving {
    fn completed<'a>(
        &'a self,
        job: &'a JobCtx,
        outcome: &'a Outcome<ToolOutput>,
        _done: Option<&'a JobDone>,
    ) -> JobFuture<'a, ()> {
        let code = match outcome {
            Outcome::Ok(_) => "ok".to_string(),
            Outcome::Error { error } => error.code.clone(),
            Outcome::PendingConfirmation(_) => "pending".to_string(),
        };
        self.log.lock().unwrap().push((
            job.id.to_string(),
            job.reservation.clone(),
            code,
            *job.cancel.borrow(),
        ));
        Box::pin(std::future::ready(()))
    }
}

/// Records what happens to reservations.
#[derive(Default)]
struct HandOvers(Mutex<Vec<String>>);

impl HandOvers {
    fn lines(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

impl Reservations for HandOvers {
    fn hand_over<'a>(
        &'a self,
        reservation: &'a str,
        from: &'a str,
        to: &'a JobId,
    ) -> JobFuture<'a, ()> {
        self.0
            .lock()
            .unwrap()
            .push(format!("hand_over {reservation} {from} {to}"));
        Box::pin(std::future::ready(()))
    }

    fn release<'a>(&'a self, reservation: &'a str, owner: &'a str) -> JobFuture<'a, ()> {
        self.0
            .lock()
            .unwrap()
            .push(format!("release {reservation} {owner}"));
        Box::pin(std::future::ready(()))
    }
}

/// A completion that says when it begins and waits until it is let go.
struct Blocking {
    entered: watch::Sender<bool>,
    go: watch::Sender<bool>,
    finished: Arc<Mutex<Vec<String>>>,
}

impl Blocking {
    fn new() -> Arc<Blocking> {
        Arc::new(Blocking {
            entered: watch::Sender::new(false),
            go: watch::Sender::new(false),
            finished: Arc::default(),
        })
    }
}

impl JobCompletion for Blocking {
    fn completed<'a>(
        &'a self,
        job: &'a JobCtx,
        _outcome: &'a Outcome<ToolOutput>,
        _done: Option<&'a JobDone>,
    ) -> JobFuture<'a, ()> {
        Box::pin(async move {
            self.entered.send_replace(true);
            let mut go = self.go.subscribe();
            let _ = go.wait_for(|g| *g).await;
            self.finished.lock().unwrap().push(job.id.to_string());
        })
    }
}

// ---------------------------------------------------------------------------------------------
// The fixture.
// ---------------------------------------------------------------------------------------------

/// An event read: `(topic, data)`.
type ReadEvent = (String, Value);

fn ws_ref(ws: &Path) -> WorkspaceRef {
    let canonical = std::fs::canonicalize(ws).expect("canonicalize");
    let text = canonical.to_string_lossy().into_owned();
    WorkspaceRef {
        id: lil_platform::Env::workspace_hash(&canonical),
        path: PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)),
    }
}

struct Fx {
    jobs: Arc<Jobs>,
    handler: Arc<TestHandler>,
    events: Arc<EventBus>,
    clock: Arc<FakeClock>,
    failpoints: Arc<FailPoints>,
    hub: Arc<WorkspaceHub>,
    states: Arc<StateRegistry>,
    open: Option<Arc<OpenWorkspace>>,
    ws: Option<PathBuf>,
    /// The events and every `(topic, data)` read from them so far.
    rx: tokio::sync::Mutex<(mpsc::Receiver<String>, Vec<ReadEvent>)>,
    /// Last: the folder can go only once nothing holds a file in it.
    env: TestEnv,
}

impl Fx {
    /// Jobs without a workspace (the suite `state.db`), with the `jobs` topic subscribed.
    async fn suite() -> Fx {
        Fx::build(false).await
    }

    /// Jobs in an opened copy of the fixture workspace.
    async fn workspace() -> Fx {
        Fx::build(true).await
    }

    async fn build(with_ws: bool) -> Fx {
        let env = TestEnv::new();
        let ws = with_ws.then(|| {
            let ws = env.copy_fixture_workspace("jobs");
            env.register_workspace(&ws, true);
            ws
        });
        let states = Arc::new(
            StateRegistry::open(&env.env, Arc::new(|what: &str| panic!("fatal: {what}"))).unwrap(),
        );
        let fake = FakeClock::new();
        let clock: Arc<dyn Clock> = fake.clone();
        let events = Arc::new(EventBus::new(clock.clone()));
        let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
        let failpoints = FailPoints::none();
        let hub = WorkspaceHub::new(
            env.env.clone(),
            states.clone(),
            events.clone(),
            clock.clone(),
            ids.clone(),
            failpoints.clone(),
            Arc::new(SystemProbe),
            lil_core::watch::WatchConfig::default(),
        );
        let jobs = Jobs::new(
            states.clone(),
            hub.clone(),
            events.clone(),
            clock,
            ids.clone(),
            failpoints.clone(),
        );
        let handler = Arc::new(TestHandler::default());
        jobs.register(handler.clone());
        let open = match &ws {
            Some(ws) => Some(hub.open(&ws_ref(ws)).await.unwrap()),
            None => None,
        };
        let (tx, rx) = mpsc::channel(8192);
        events.attach(1, tx);
        events
            .subscribe(1, &["jobs".to_string()], &BTreeMap::new())
            .await;
        Fx {
            jobs,
            handler,
            events,
            clock: fake,
            failpoints,
            hub,
            states,
            open,
            ws,
            rx: tokio::sync::Mutex::new((rx, Vec::new())),
            env,
        }
    }

    /// A caller of kind `caller` in the fixture's scope, with idempotency key `key`.
    fn ctx_as(&self, caller: CallerKind, key: Option<&str>, trace_id: &str) -> JobCaller {
        let ws = self
            .open
            .as_ref()
            .map_or("none".to_string(), |o| o.ws.id.clone());
        JobCaller {
            idem_scope: format!("{caller}|{ws}"),
            caller,
            workspace: self.open.clone(),
            trace_id: trace_id.to_string(),
            idem_key: key.map(str::to_string),
            call_id: "c_0000000000000001".into(),
            reservation: None,
            submitted: Arc::new(SubmittedSlot::new()),
            origin: Some(JobOrigin {
                tool: "t.submit".into(),
                arguments: json!({}),
            }),
            retry_of: None,
        }
    }

    fn ctx(&self) -> JobCaller {
        self.ctx_as(CallerKind::Cli, None, "t_jobs")
    }

    async fn submit(&self, spec: JobSpec) -> JobSummary {
        self.jobs.submit(&self.ctx(), spec).await.unwrap()
    }

    async fn row(&self, id: &str) -> JobRow {
        let db = match &self.open {
            Some(open) => open.state.clone(),
            None => self.states.suite_db(),
        };
        record::get(&db, id).await.unwrap().unwrap()
    }

    /// Reads the `jobs` topic until `id` reaches a final status (no timer): its summary.
    async fn finished(&self, id: &str) -> JobSummary {
        self.event_until(|data| {
            data["kind"] == "job"
                && data["job"]["job_id"] == id
                && matches!(
                    data["job"]["status"].as_str(),
                    Some("succeeded" | "failed" | "cancelled")
                )
        })
        .await
        .map(|data| serde_json::from_value(data["job"].clone()).unwrap())
        .unwrap()
    }

    /// The first event (read before or now) whose `data` satisfies `f`.
    async fn event_until(&self, f: impl Fn(&Value) -> bool) -> Option<Value> {
        let mut guard = self.rx.lock().await;
        let (rx, seen) = &mut *guard;
        if let Some((_, data)) = seen.iter().find(|(_, d)| f(d)) {
            return Some(data.clone());
        }
        while let Some(line) = rx.recv().await {
            let event: Value = serde_json::from_str(&line).unwrap();
            let (topic, data) = (
                event["params"]["topic"].as_str().unwrap().to_string(),
                event["params"]["data"].clone(),
            );
            seen.push((topic, data.clone()));
            if f(&data) {
                return Some(data);
            }
        }
        None
    }

    /// Every event of `topic` (read before or now) up to the first for which `f` holds.
    async fn events_until(&self, topic: &str, f: impl Fn(&Value) -> bool) -> Vec<Value> {
        let stop = |t: &str, d: &Value| t == topic && f(d);
        let mut guard = self.rx.lock().await;
        let (rx, seen) = &mut *guard;
        while !seen.iter().any(|(t, d)| stop(t, d)) {
            let Some(line) = rx.recv().await else {
                break;
            };
            let event: Value = serde_json::from_str(&line).unwrap();
            seen.push((
                event["params"]["topic"].as_str().unwrap().to_string(),
                event["params"]["data"].clone(),
            ));
        }
        let mut out = Vec::new();
        for (t, d) in seen.iter().filter(|(t, _)| t == topic) {
            out.push(d.clone());
            if stop(t, d) {
                break;
            }
        }
        out
    }

    async fn subscribe(&self, topic: &str) {
        self.events
            .subscribe(1, &[topic.to_string()], &BTreeMap::new())
            .await;
    }

    /// The workspace's jobs log lines, in file order.
    fn log_lines(&self) -> Vec<Value> {
        let dir = self.ws.as_ref().unwrap().join("queue");
        let mut lines = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if name.starts_with("jobs.") && name.ends_with(".jsonl") {
                for line in std::fs::read_to_string(&path).unwrap().lines() {
                    lines.push(serde_json::from_str(line).unwrap());
                }
            }
        }
        lines
    }

    async fn shutdown(self) {
        let Fx {
            jobs,
            hub,
            states,
            open,
            env,
            ..
        } = self;
        drop((jobs, open));
        hub.close_all().await;
        tokio::task::spawn_blocking(move || states.close())
            .await
            .unwrap();
        drop(hub);
        drop(env);
    }
}

/// A `t.job` spec in `lane` of class `priority` with handler arguments `args`.
fn spec(lane: Lane, priority: Priority, args: Value) -> JobSpec {
    JobSpec {
        kind: "t.job",
        lane,
        priority,
        module: "test".to_string(),
        args,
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

fn gated(lane: Lane, priority: Priority, gate: &str) -> JobSpec {
    spec(lane, priority, json!({"gate": gate}))
}

fn is_job_id(id: &str) -> bool {
    id.strip_prefix("j_")
        .is_some_and(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

// ---------------------------------------------------------------------------------------------
// Helpers that more than one part uses.
// ---------------------------------------------------------------------------------------------

/// Starts `lane`'s jobs one by one: opens each started job's gate and returns the start order.
async fn start_order(fx: &Fx, count: usize) -> Vec<String> {
    for n in 1..=count {
        fx.handler.until(|s| s.runs.len() >= n).await;
        let job = fx.handler.runs()[n - 1].job.clone();
        fx.handler.open(&job);
        fx.finished(&job).await;
    }
    fx.handler.started()
}

/// A `gpu-heavy` job gated on its own id (the gate is opened by [`start_order`]).
async fn self_gated(fx: &Fx, priority: Priority, group: Option<&str>) -> String {
    let mut s = spec(Lane::GpuHeavy, priority, json!({"gate_self": true}));
    s.group = group.map(str::to_string);
    fx.submit(s).await.job_id
}

/// What [`Reserving`] logged: per job, its reservation, its outcome code, its cancel flag.
type Ends = Vec<(String, Option<String>, String, bool)>;

fn reserving(fx: &Fx) -> Arc<Mutex<Ends>> {
    let log: Arc<Mutex<Ends>> = Arc::default();
    fx.jobs
        .add_completion(Arc::new(Reserving { log: log.clone() }));
    log
}

fn seen(log: &Arc<Mutex<Ends>>) -> Ends {
    log.lock().unwrap().clone()
}

/// Waits (no timer) for a `jobs` event of `id` with `substatus`; its summary.
async fn until_substatus(fx: &Fx, id: &str, substatus: &str) -> JobSummary {
    let data = fx
        .event_until(|d| {
            d["kind"] == "job" && d["job"]["job_id"] == id && d["job"]["substatus"] == substatus
        })
        .await
        .unwrap();
    serde_json::from_value(data["job"].clone()).unwrap()
}

/// Ids for a restarted "core", apart from the fixture's (its rows keep theirs).
#[derive(Debug)]
struct LaterIds(std::sync::atomic::AtomicU64);

impl IdSource for LaterIds {
    fn id(&self, prefix: &str) -> String {
        let n = self.0.fetch_add(1, Ordering::SeqCst) + 1;
        format!("{prefix}_{:016}", 9_000_000 + n)
    }

    fn uuid(&self) -> String {
        let n = self.0.fetch_add(1, Ordering::SeqCst) + 1;
        format!("00000000-0000-4000-9000-{n:012x}")
    }
}

fn later_ids() -> Arc<dyn IdSource> {
    Arc::new(LaterIds(std::sync::atomic::AtomicU64::new(0)))
}

/// A new "core" on the fixture's state: a new `Jobs` with fresh handlers (`t.job` and director
/// tasks), recovered. The earlier `Jobs` is left as a killed core leaves its jobs: its running
/// job never ends.
async fn restart(fx: &Fx) -> (Arc<Jobs>, Arc<TestHandler>, Vec<String>) {
    let restarted = Jobs::new(
        fx.states.clone(),
        fx.hub.clone(),
        fx.events.clone(),
        fx.clock.clone(),
        later_ids(),
        fx.failpoints.clone(),
    );
    let fresh = Arc::new(TestHandler::default());
    restarted.register(fresh.clone());
    restarted.register(Arc::new(Director(fresh.clone())));
    let marked = restarted
        .recover_suite()
        .await
        .unwrap()
        .into_iter()
        .map(|id| id.0)
        .collect();
    (restarted, fresh, marked)
}

/// A `t.job` running gated on `gate` in `lane`, started.
async fn running_gate(fx: &Fx, lane: Lane, gate: &str) -> JobSummary {
    let job = fx.submit(gated(lane, Priority::Agent, gate)).await;
    fx.handler.until_started(&job.job_id).await;
    job
}
