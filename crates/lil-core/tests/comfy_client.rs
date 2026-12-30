//! The ComfyUI client and the `comfy.prompt` jobs (ARCH-021, ARCH-033, ARCH-060, ARCH-072,
//! ARCH-080, CORE-120, CORE-123, CORE-128, CORE-130, QA-009, QA-051): core-minted prompt ids
//! persisted before the POST, a status check before any resubmission, one suite prompt in
//! ComfyUI per lane, the stable client id and `preview_method`, staged and verified outputs,
//! hash-named reference-counted uploads, the per-job cancel, restarts that interrupt and
//! salvage, OOM retries, previews, execution windows and the watchdog's start, engine text as
//! untrusted detail, and outside cancels.
//!
//! Each test drives the jobs and the engines in process against the in-process `FakeComfy`
//! (attached, with its `root`), the fake clock and `SeqIds`; nothing real is started (QA-038).
//! The fake answers over loopback sockets, so the runtime runs in real time; wall-clock
//! durations here are failure deadlines and poll pauses only (QA-031).
//!
//! The tests lie in `comfy_client/`, one file per subject. This file holds the fixture and the
//! helpers that more than one of them uses.
#![allow(
    clippy::result_large_err,
    reason = "JobFailure holds the wire ErrorBody, as in lil-core itself"
)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lil_core::engines::Engines;
use lil_core::engines::comfyui::{
    ComfyClient, DEFAULT_EXPECTED_SECS, PROMPT_KIND, prefix_outputs, prompt_spec,
};
use lil_core::events::EventBus;
use lil_core::jobs::record::{self, JobRow};
use lil_core::jobs::{
    EngineKind, ExecWindow, JobCaller, JobCompletion, JobCtx, JobDone, JobFilter, JobFuture, JobId,
    JobOrigin, JobStatus, JobSummary, Jobs, Lane, PauseReason, Priority, SubmittedSlot, Substatus,
};
use lil_core::state::StateRegistry;
use lil_core::store::FailPoints;
use lil_core::telemetry::{HwSources, PowerSettings, Telemetry, TickMode};
use lil_core::workspace::{OpenWorkspace, WorkspaceHub, WorkspaceRef};
use lil_platform::fs::SystemProbe;
use lil_platform::sockets::OsSockets;
use lil_platform::{Clock, IdSource};
use lil_protocol::{CallerKind, Outcome, ToolOutput};
use lil_testkit::{FakeClock, FakeComfy, FakeFailure, FakeRequest, SeqIds, Stall, TestEnv};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tokio::sync::mpsc;

#[path = "comfy_client/cancel.rs"]
mod cancel;
#[path = "comfy_client/errors.rs"]
mod errors;
#[path = "comfy_client/outputs.rs"]
mod outputs;
#[path = "comfy_client/progress.rs"]
mod progress;
#[path = "comfy_client/side_effects.rs"]
mod side_effects;
#[path = "comfy_client/submit.rs"]
mod submit;
#[path = "comfy_client/waited_out.rs"]
mod waited_out;
#[path = "comfy_client/withdraw.rs"]
mod withdraw;

/// How long a test waits for something before it fails (never a pass condition).
const DEADLINE: Duration = Duration::from_secs(30);
/// Pause between polls of a state that changes on its own.
const POLL: Duration = Duration::from_millis(20);

// ---------------------------------------------------------------------------------------------
// The rig.
// ---------------------------------------------------------------------------------------------

/// Keeps every finished job's execution windows (`JobCtx::windows`: every attempt's).
#[derive(Default)]
struct Windows(Mutex<Vec<(String, Vec<ExecWindow>)>>);

impl JobCompletion for Windows {
    fn completed<'a>(
        &'a self,
        job: &'a JobCtx,
        _outcome: &'a Outcome<ToolOutput>,
        done: Option<&'a JobDone>,
    ) -> JobFuture<'a, ()> {
        if let Some(done) = done {
            for w in &done.windows {
                assert!(
                    job.windows().contains(w),
                    "a success's window is in the job's"
                );
            }
        }
        self.0
            .lock()
            .unwrap()
            .push((job.id.to_string(), job.windows()));
        Box::pin(std::future::ready(()))
    }
}

/// The jobs and the engines of one in-process "core" over `env`, attached to a fake.
struct Rig {
    jobs: Arc<Jobs>,
    engines: Arc<Engines>,
    events: Arc<EventBus>,
    clock: Arc<FakeClock>,
    failpoints: Arc<FailPoints>,
    windows: Arc<Windows>,
    states: Arc<StateRegistry>,
    hub: Arc<WorkspaceHub>,
    /// The workspace the rig's jobs run in ([`Rig::in_workspace`]); `None`: the suite's.
    open: Option<Arc<OpenWorkspace>>,
    telemetry: Arc<Telemetry>,
}

/// The `WorkspaceRef` of the folder `ws`.
fn ws_ref(ws: &Path) -> WorkspaceRef {
    let canonical = std::fs::canonicalize(ws).expect("canonicalize");
    let text = canonical.to_string_lossy().into_owned();
    WorkspaceRef {
        id: lil_platform::Env::workspace_hash(&canonical),
        path: std::path::PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)),
    }
}

/// `[engines.comfyui]` for the attached `fake`, with its `root`.
fn attach(env: &TestEnv, fake: &FakeComfy) {
    env.suite_toml_set(&format!(
        "[engines.comfyui]\nport = {}\nroot = '{}'\nautostart = false\n",
        fake.port(),
        fake.root().to_str().unwrap()
    ));
}

impl Rig {
    /// A rig over `env` (whose `suite.toml` attaches the fake), with a fresh fake clock.
    fn new(env: &TestEnv) -> Rig {
        Rig::with_ids(env, Arc::new(SeqIds::new()))
    }

    /// [`Rig::new`] with `ids` (a later "core" on the same state goes on counting).
    fn with_ids(env: &TestEnv, ids: Arc<SeqIds>) -> Rig {
        let states = Arc::new(
            StateRegistry::open(&env.env, Arc::new(|what: &str| panic!("fatal: {what}"))).unwrap(),
        );
        let clock = FakeClock::new();
        let dyn_clock: Arc<dyn Clock> = clock.clone();
        let events = Arc::new(EventBus::new(dyn_clock.clone()));
        let ids: Arc<dyn IdSource> = ids;
        let failpoints = FailPoints::none();
        let hub = WorkspaceHub::new(
            env.env.clone(),
            states.clone(),
            events.clone(),
            dyn_clock.clone(),
            ids.clone(),
            failpoints.clone(),
            Arc::new(SystemProbe),
            lil_core::watch::WatchConfig::default(),
        );
        let jobs = Jobs::new(
            states.clone(),
            hub.clone(),
            events.clone(),
            dyn_clock.clone(),
            ids,
            failpoints.clone(),
        );
        let windows = Arc::new(Windows::default());
        jobs.add_completion(windows.clone());
        let telemetry = Telemetry::start(
            HwSources::none(),
            env.env.local_dir().join("telemetry.db"),
            dyn_clock.clone(),
            PowerSettings::default(),
            events.clone(),
            TickMode::Manual,
        );
        let engines = Engines::new(
            env.env.clone(),
            jobs.clone(),
            telemetry.clone(),
            events.clone(),
            dyn_clock,
            failpoints.clone(),
            Arc::new(NoUsage),
            Arc::new(OsSockets),
        );
        Rig {
            jobs,
            engines,
            events,
            clock,
            failpoints,
            windows,
            states,
            hub,
            open: None,
            telemetry,
        }
    }

    /// [`Rig::new`] whose jobs run in a new workspace `ws-comfy` (registered and opened).
    async fn in_workspace(env: &TestEnv) -> Rig {
        let ws = env.make_workspace("comfy");
        env.register_workspace(&ws, true);
        let mut rig = Rig::new(env);
        rig.open = Some(rig.hub.open(&ws_ref(&ws)).await.unwrap());
        rig
    }

    fn caller(&self) -> JobCaller {
        self.caller_as(CallerKind::Cli)
    }

    fn caller_as(&self, caller: CallerKind) -> JobCaller {
        let ws = self
            .open
            .as_ref()
            .map_or("none".to_string(), |o| o.ws.id.clone());
        JobCaller {
            idem_scope: format!("{caller}|{ws}"),
            caller,
            workspace: self.open.clone(),
            trace_id: "t_comfy".into(),
            idem_key: None,
            call_id: "c_0000000000000001".into(),
            reservation: None,
            submitted: Arc::new(SubmittedSlot::new()),
            origin: None,
            retry_of: None,
        }
    }

    /// Submits a `comfy.prompt` job with `args` in class `priority`; returns its id.
    async fn submit(&self, args: Value, priority: Priority) -> String {
        self.submit_with(args, priority, DEFAULT_EXPECTED_SECS)
            .await
    }

    async fn submit_with(&self, args: Value, priority: Priority, expected_secs: u32) -> String {
        let spec = prompt_spec(args, priority, "test", None, expected_secs);
        assert_eq!(spec.kind, PROMPT_KIND);
        self.jobs.submit(&self.caller(), spec).await.unwrap().job_id
    }

    /// Waits until the job is done; returns its summary.
    async fn done(&self, id: &str) -> JobSummary {
        let (job, done) = self
            .jobs
            .wait(&self.caller(), &JobId(id.into()), DEADLINE)
            .await
            .unwrap();
        assert!(done, "job {id} did not end: {job:?}");
        job
    }

    async fn summary(&self, id: &str) -> JobSummary {
        self.jobs
            .get(&self.caller(), &JobId(id.into()))
            .await
            .unwrap()
    }

    async fn row(&self, id: &str) -> JobRow {
        let db = match &self.open {
            Some(open) => &*open.state,
            None => self.states.suite(),
        };
        record::get(db, id).await.unwrap().unwrap()
    }

    /// Submits `args` as a job with external side effects (paid or hosted work).
    async fn submit_external(&self, args: Value, priority: Priority) -> String {
        let mut spec = prompt_spec(args, priority, "test", None, DEFAULT_EXPECTED_SECS);
        spec.external_side_effects = true;
        self.jobs.submit(&self.caller(), spec).await.unwrap().job_id
    }

    /// Polls until the job's summary satisfies `pred`; returns it.
    async fn until(&self, id: &str, what: &str, pred: impl Fn(&JobSummary) -> bool) -> JobSummary {
        let deadline = Instant::now() + DEADLINE;
        loop {
            let job = self.summary(id).await;
            if pred(&job) {
                return job;
            }
            assert!(
                Instant::now() < deadline,
                "{what}: not within {DEADLINE:?}: {job:?}"
            );
            tokio::time::sleep(POLL).await;
        }
    }

    async fn executing(&self, id: &str) -> JobSummary {
        self.until(id, "executing", |j| {
            j.substatus.as_deref() == Some("executing")
        })
        .await
    }

    async fn all_jobs(&self) -> Vec<JobSummary> {
        self.jobs
            .list(&self.caller(), JobFilter::default())
            .await
            .unwrap()
            .0
    }

    /// Closes the rig's databases (as a core's shutdown does), so another rig can open them.
    async fn close(mut self) {
        let (states, telemetry) = (self.states.clone(), self.telemetry.clone());
        if let Some(open) = self.open.take() {
            drop(open);
        }
        drop(self);
        telemetry.shutdown().await.expect("telemetry.db closes");
        tokio::task::spawn_blocking(move || states.close())
            .await
            .unwrap();
    }

    /// [`Rig::close`], then removes the folder of `env`, the rig's, which nothing may hold a file
    /// in any more: a task of the engines or the jobs that hasn't ended holds the databases open
    /// past the test's end otherwise.
    async fn shutdown(self, env: TestEnv) {
        self.close().await;
        if let Err(left) = env.close() {
            panic!("the test's folder was left behind: {left:?}");
        }
    }
}

/// A usage sink that keeps nothing.
struct NoUsage;

impl lil_core::meter::UsageSink for NoUsage {
    fn record<'a>(
        &'a self,
        _u: lil_core::meter::UsageDraft,
        _ctx: lil_core::meter::UsageCtx,
    ) -> futures_util::future::BoxFuture<'a, ()> {
        Box::pin(std::future::ready(()))
    }
}

/// The tiny graph: an `EmptyImage` node and `outputs` `SaveImage` nodes.
fn tiny(outputs: u32) -> Value {
    let mut graph = serde_json::Map::new();
    graph.insert(
        "1".into(),
        json!({"class_type": "EmptyImage",
               "inputs": {"width": 64, "height": 64, "batch_size": 1, "color": 0}}),
    );
    for n in 0..outputs {
        graph.insert(
            (n + 2).to_string(),
            json!({"class_type": "SaveImage",
                   "inputs": {"images": ["1", 0], "filename_prefix": "ComfyUI"}}),
        );
    }
    Value::Object(graph)
}

fn tiny_args(outputs: u32) -> Value {
    json!({"graph": tiny(outputs)})
}

fn bare(path: &str) -> &str {
    path.trim_start_matches("/api")
}

/// The bodies of the `POST /prompt`s the fake saw.
fn posted(fake: &FakeComfy) -> Vec<Value> {
    fake.requests()
        .into_iter()
        .filter(|r| r.method == "POST" && bare(&r.path) == "/prompt")
        .map(|r| r.body.unwrap_or(Value::Null))
        .collect()
}

fn count(fake: &FakeComfy, method: &str, path: &str) -> usize {
    fake.requests()
        .iter()
        .filter(|r| r.method == method && bare(&r.path) == path)
        .count()
}

/// Requests other than the supervisor's `/system_stats` probes and the websocket.
fn job_requests(fake: &FakeComfy) -> Vec<FakeRequest> {
    fake.requests()
        .into_iter()
        .filter(|r| !matches!(bare(&r.path), "/system_stats" | "/ws"))
        .collect()
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn files_with_prefix(dir: &Path, prefix: &str) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|it| {
            it.filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with(prefix))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// A canonical lowercase UUID version 4:
/// `^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$`.
fn is_uuid_v4(s: &str) -> bool {
    let b = s.as_bytes();
    s.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            14 => *c == b'4',
            19 => matches!(c, b'8' | b'9' | b'a' | b'b'),
            _ => c.is_ascii_digit() || (b'a'..=b'f').contains(c),
        })
}

/// One raw `POST <path>` to the fake (an outside client).
fn post_raw(port: u16, path: &str) -> u16 {
    use std::io::{Read as _, Write as _};
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut answer = String::new();
    let _ = stream.read_to_string(&mut answer);
    answer
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------------------------
// Helpers that more than one part uses.
// ---------------------------------------------------------------------------------------------

/// Submits the tiny graph as a tool call would (with an origin, so an agent may `job.retry`
/// it), with `external_side_effects` as given; returns the job id.
async fn submit_as_tool(rig: &Rig, external: bool) -> String {
    let mut spec = prompt_spec(
        tiny_args(1),
        Priority::Agent,
        "test",
        None,
        DEFAULT_EXPECTED_SECS,
    );
    spec.external_side_effects = external;
    let mut caller = rig.caller();
    caller.origin = Some(JobOrigin {
        tool: "test.comfy_submit".into(),
        arguments: json!({}),
    });
    rig.jobs.submit(&caller, spec).await.unwrap().job_id
}

/// The windows the completions saw for `id`.
fn job_windows(rig: &Rig, id: &str) -> Vec<ExecWindow> {
    rig.windows
        .0
        .lock()
        .unwrap()
        .iter()
        .find(|(job, _)| job == id)
        .map(|(_, w)| w.clone())
        .unwrap_or_default()
}

/// The `jobs` row an earlier core left for `job_id`: a `comfy.prompt` job in `substatus`
/// whose prompt is `prompt_id`.
fn earlier_row(job_id: &str, prompt_id: &str, substatus: Substatus, external: bool) -> JobRow {
    let mut graph = tiny(1);
    prefix_outputs(&mut graph, &JobId(job_id.into()));
    JobRow {
        seq: 0,
        job_id: job_id.into(),
        kind: PROMPT_KIND.into(),
        lane: Lane::GpuHeavy,
        priority: Priority::Agent,
        module: "test".into(),
        args: json!({"graph": graph}),
        project: None,
        asset_id: None,
        doc_id: None,
        status: substatus.status(),
        substatus: Some(substatus),
        attempt: 1,
        created_utc: 0,
        updated_utc: 0,
        started_utc: Some(0),
        finished_utc: None,
        watchdog: None,
        vram_unchecked: false,
        error: None,
        result: None,
        retry_of: None,
        trace_id: "t_earlier".into(),
        idem_scope: None,
        idem_key: None,
        args_hash: "h".into(),
        expected_secs: DEFAULT_EXPECTED_SECS,
        expected_output_bytes: 0,
        vram_need_mib: None,
        engine: Some(EngineKind::ComfyUi),
        group: None,
        external_side_effects: external,
        reservation: None,
        origin: Some(JobOrigin {
            tool: "test.comfy_submit".into(),
            arguments: json!({}),
        }),
        external_id: Some(prompt_id.into()),
        batch_id: String::new(),
        batch_index: 0,
        order_key: 0,
        started_by: None,
        status_seq: Vec::new(),
        report: Default::default(),
        withdrawn_id: None,
        estimate: None,
        estimate_key: None,
    }
}

/// Posts `row`'s graph to the fake as the earlier core did.
async fn post_as_earlier_core(fake: &FakeComfy, row: &JobRow) {
    let client = ComfyClient::new(&fake.url())
        .unwrap()
        .with_client_id("earlier-core".into());
    client
        .submit(
            row.external_id.as_deref().unwrap(),
            &row.args["graph"],
            "taesd",
            "t_earlier",
        )
        .await
        .unwrap();
}

/// Polls until the `gpu-heavy` lane counts `n` withdrawn prompts: a pause answers at once,
/// and its withdrawals run on their own.
async fn until_withdrawn(rig: &Rig, n: u32) {
    let deadline = Instant::now() + DEADLINE;
    loop {
        let state = rig.jobs.queue_state(Lane::GpuHeavy);
        if state.withdrawn == n {
            return;
        }
        assert!(Instant::now() < deadline, "not {n} withdrawn: {state:?}");
        tokio::time::sleep(POLL).await;
    }
}

/// The index of the first request after `from` that `f` matches.
fn first_after(requests: &[FakeRequest], from: usize, f: impl Fn(&FakeRequest) -> bool) -> usize {
    requests[from..]
        .iter()
        .position(f)
        .map(|i| i + from)
        .unwrap_or_else(|| panic!("no such request after {from}: {:?}", &requests[from..]))
}

/// The `POST /queue {"delete": [...]}` withdrawals the fake saw, by the prompt ids they named.
fn queue_deletes(fake: &FakeComfy) -> Vec<Value> {
    fake.requests()
        .into_iter()
        .filter(|r| r.method == "POST" && bare(&r.path) == "/queue")
        .map(|r| r.body.unwrap_or(Value::Null)["delete"].clone())
        .collect()
}
