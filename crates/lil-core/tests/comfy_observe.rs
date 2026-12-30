//! ComfyUI observation (ARCH-020, ARCH-057, ARCH-060, ARCH-069, CORE-018, CORE-093, CORE-123,
//! CORE-130): outside jobs that keep the core up, are waited for and never cancelled, polled
//! every 2 s; unattributed usage for paid outside prompts; the environment capture; the model
//! inventory by hash; and the graph checks before the POST (partner nodes, model files).
//!
//! Each test drives the jobs and the engines in process against the in-process `FakeComfy`
//! (attached), with the GPU scheduler as the jobs' admission; nothing real is started
//! (QA-038). The fake answers over loopback sockets, so most tests run in real time; wall-clock
//! durations are failure deadlines and poll pauses only (QA-031). The polling test runs on a
//! paused clock.
#![allow(
    clippy::result_large_err,
    reason = "JobFailure holds the wire ErrorBody, as in lil-core itself"
)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lil_core::diagnostics::envrecord::CORE_START;
use lil_core::diagnostics::{
    Component, Diagnostics, DiagnosticsSources, Place, STORE_FILE, Store, finding_id,
};
use lil_core::engines::comfyui::inventory::{self, ModelFile};
use lil_core::engines::comfyui::{INVENTORY_KIND, ModelFolders, environment, prompt_spec};
use lil_core::engines::{EngineState, EngineStatus, Engines};
use lil_core::events::EventBus;
use lil_core::jobs::scheduler::GpuScheduler;
use lil_core::jobs::{
    JobCaller, JobFilter, JobId, JobOrigin, JobStatus, JobSummary, Jobs, Priority, SubmittedSlot,
};
use lil_core::lifecycle::{DrainReason, IDLE_EXIT_AFTER, IdleBlocker, Lifecycle};
use lil_core::meter::{Attribution, UsageCtx, UsageDraft, UsageSink, UsageStatus};
use lil_core::state::StateRegistry;
use lil_core::store::FailPoints;
use lil_core::telemetry::{HwSources, PowerSettings, Telemetry, TickMode};
use lil_core::workspace::WorkspaceHub;
use lil_platform::fs::{FileIdentity, Probe, SystemProbe, VolumeInfo};
use lil_platform::sockets::OsSockets;
use lil_platform::{Clock, IdSource};
use lil_protocol::{CallerKind, codes};
use lil_testkit::{FakeClock, FakeComfy, SeqIds, TestEnv};
use serde_json::{Value, json};

#[path = "comfy_observe/extra_models.rs"]
mod extra_models;

/// How long a test waits for something before it fails (never a pass condition).
const DEADLINE: Duration = Duration::from_secs(30);
/// Pause between polls of a state that changes on its own.
const POLL: Duration = Duration::from_millis(20);
/// No model folder but `<root>\models`.
static NO_FOLDERS: ModelFolders = ModelFolders {
    folders: Vec::new(),
    unread: Vec::new(),
};

/// Keeps every usage draft.
#[derive(Default)]
struct Drafts(Mutex<Vec<(UsageDraft, UsageCtx)>>);

impl UsageSink for Drafts {
    fn record<'a>(
        &'a self,
        u: UsageDraft,
        ctx: UsageCtx,
    ) -> futures_util::future::BoxFuture<'a, ()> {
        self.0.lock().unwrap().push((u, ctx));
        Box::pin(std::future::ready(()))
    }
}

impl Drafts {
    fn all(&self) -> Vec<UsageDraft> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .map(|(d, _)| d.clone())
            .collect()
    }
}

/// The jobs and the engines of one in-process "core" over `env`, the GPU scheduler their
/// admission (no GPU source: no VRAM check).
struct Rig {
    events: Arc<EventBus>,
    jobs: Arc<Jobs>,
    engines: Arc<Engines>,
    drafts: Arc<Drafts>,
    states: Arc<StateRegistry>,
    _telemetry: Arc<Telemetry>,
}

/// `[engines.comfyui]` for the attached `fake`, with its `root` when `root` is true.
fn attach(env: &TestEnv, fake: &FakeComfy, root: bool) {
    let root = if root {
        format!("root = '{}'\n", fake.root().to_str().unwrap())
    } else {
        String::new()
    };
    env.suite_toml_set(&format!(
        "[engines.comfyui]\nport = {}\n{root}autostart = false\n",
        fake.port()
    ));
}

impl Rig {
    fn new(env: &TestEnv) -> Rig {
        Rig::with_drafts(env, Arc::default())
    }

    /// A rig whose usage drafts go to `drafts` (a later "core" on the same state shares them).
    fn with_drafts(env: &TestEnv, drafts: Arc<Drafts>) -> Rig {
        let states = Arc::new(
            StateRegistry::open(&env.env, Arc::new(|what: &str| panic!("fatal: {what}"))).unwrap(),
        );
        let clock: Arc<dyn Clock> = FakeClock::new();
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
            hub,
            events.clone(),
            clock.clone(),
            ids,
            failpoints.clone(),
        );
        let telemetry = Telemetry::start(
            HwSources::none(),
            env.env.local_dir().join("telemetry.db"),
            clock.clone(),
            PowerSettings::default(),
            events.clone(),
            TickMode::Manual,
        );
        let engines = Engines::new(
            env.env.clone(),
            jobs.clone(),
            telemetry.clone(),
            events.clone(),
            clock,
            failpoints,
            drafts.clone(),
            Arc::new(OsSockets),
        );
        jobs.set_admission(GpuScheduler::new(telemetry.clone(), engines.clone()));
        Rig {
            events,
            jobs,
            engines,
            drafts,
            states,
            _telemetry: telemetry,
        }
    }

    /// Closes the rig's databases (as a core's end does), so another rig can open them.
    async fn close(self) {
        let states = self.states.clone();
        drop(self);
        tokio::task::spawn_blocking(move || states.close())
            .await
            .unwrap();
    }

    fn caller(&self) -> JobCaller {
        JobCaller {
            idem_scope: "cli|none".into(),
            caller: CallerKind::Cli,
            workspace: None,
            trace_id: "t_observe".into(),
            idem_key: None,
            call_id: "c_0000000000000001".into(),
            reservation: None,
            submitted: Arc::new(SubmittedSlot::new()),
            origin: None,
            retry_of: None,
        }
    }

    async fn comfy(&self) -> EngineStatus {
        self.engines.status().await.remove(0)
    }

    /// Waits until the attached engine is ready.
    async fn ready(&self) {
        let deadline = Instant::now() + DEADLINE;
        while self.comfy().await.state != EngineState::Ready {
            assert!(Instant::now() < deadline, "the engine never became ready");
            self.engines.tick().await;
            tokio::time::sleep(POLL).await;
        }
    }

    async fn submit(&self, graph: Value) -> String {
        let spec = prompt_spec(json!({"graph": graph}), Priority::Agent, "test", None, 60);
        self.jobs.submit(&self.caller(), spec).await.unwrap().job_id
    }

    async fn summary(&self, id: &str) -> JobSummary {
        self.jobs
            .get(&self.caller(), &JobId(id.into()))
            .await
            .unwrap()
    }

    async fn done(&self, id: &str) -> JobSummary {
        let (job, done) = self
            .jobs
            .wait(&self.caller(), &JobId(id.into()), DEADLINE)
            .await
            .unwrap();
        assert!(done, "job {id} did not end: {job:?}");
        job
    }

    /// Starts the observation and waits until its first inventory has succeeded.
    async fn observed(&self) -> JobSummary {
        self.engines.observe();
        let deadline = Instant::now() + DEADLINE;
        loop {
            let filter = JobFilter {
                kind: Some(INVENTORY_KIND.to_string()),
                ..JobFilter::default()
            };
            let (jobs, _) = self.jobs.list(&self.caller(), filter).await.unwrap();
            if let Some(job) = jobs.into_iter().find(|j| j.status.is_final()) {
                assert_eq!(job.status, JobStatus::Succeeded, "{job:?}");
                return job;
            }
            assert!(
                Instant::now() < deadline,
                "no inventory within {DEADLINE:?}"
            );
            tokio::time::sleep(POLL).await;
        }
    }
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

/// A one-`SaveImage` graph with the extra nodes `more`.
fn graph_with(more: Value) -> Value {
    let mut graph = json!({
        "1": {"class_type": "EmptyImage",
              "inputs": {"width": 64, "height": 64, "batch_size": 1, "color": 0}},
        "2": {"class_type": "SaveImage", "inputs": {"images": ["1", 0], "filename_prefix": "x"}},
    });
    for (k, v) in more.as_object().unwrap() {
        graph[k] = v.clone();
    }
    graph
}

/// The fake's default object info plus `extra`.
fn object_info(extra: Value) -> Value {
    let mut info = json!({
        "EmptyImage": {"api_node": false},
        "SaveImage": {"api_node": false},
        "KSampler": {"api_node": false},
        "CheckpointLoaderSimple": {"api_node": false},
    });
    for (k, v) in extra.as_object().unwrap() {
        info[k] = v.clone();
    }
    info
}

// ---------------------------------------------------------------------------------------------
// Outside jobs (ARCH-020, ARCH-069).
// ---------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-020, ARCH-069
async fn outside_jobs_block_idle_and_are_never_cancelled() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    let outside = fake.add_outside_prompt(true, None);
    let rig = Rig::new(&env);
    rig.ready().await;
    let watch = rig.engines.outside_watch();
    assert!(!watch.busy(), "nothing polled yet");

    rig.engines.poll_outside().await;
    assert_eq!((watch.running(), watch.queued()), (1, 0));
    assert!(watch.busy(), "an outside job keeps the core up");
    let status = rig.comfy().await;
    assert_eq!(
        (status.outside_jobs.running, status.outside_jobs.queued),
        (1, 0)
    );

    // Neither the drain's step nor the shutdown's prompt cancel touches it.
    rig.jobs.persist_interrupted_step().run().await;
    rig.engines.cancel_prompts_step().run().await;
    let touched: Vec<_> = fake
        .requests()
        .into_iter()
        .filter(|r| {
            r.path.ends_with("/interrupt")
                || (r.method == "POST"
                    && (r.path.contains(&outside)
                        || r.body
                            .as_ref()
                            .is_some_and(|b| b.to_string().contains(&outside))))
        })
        .collect();
    assert!(
        touched.is_empty(),
        "the outside job was touched: {touched:?}"
    );
    assert!(watch.busy());
    // A requested drain waits for the outside render that runs: stopping the engine would
    // kill it (plan 4c follow-up). Any other drain is not held by it.
    let clock: Arc<dyn Clock> = FakeClock::new();
    let requested = Lifecycle::new(clock.clone(), IDLE_EXIT_AFTER);
    watch.follow_drain(&requested);
    requested.begin_drain(DrainReason::Requested);
    assert!(watch.busy(), "an outside render holds a requested drain");
    assert!(watch.holds_drain());
    let session_end = Lifecycle::new(clock, IDLE_EXIT_AFTER);
    watch.follow_drain(&session_end);
    session_end.begin_drain(DrainReason::SessionEnd);
    assert!(!watch.busy(), "an outside job holds no other drain");
    watch.follow_drain(&requested);
    assert_eq!(watch.running(), 1);

    fake.release(&outside);
    let deadline = Instant::now() + DEADLINE;
    loop {
        rig.engines.poll_outside().await;
        if watch.running() == 0 {
            break;
        }
        assert!(Instant::now() < deadline, "the outside job never ended");
        tokio::time::sleep(POLL).await;
    }
    assert!(!watch.any(), "freed on the next poll after it ended");
    assert!(
        !watch.busy(),
        "the requested drain goes on once the render ended"
    );
}

/// An attached engine that is ready, and the model inventory the core runs for it on its own,
/// are no work that stopping the core would stop (ARCH-023): `lil core stop` drains at once.
/// An outside prompt being watched, and a job a tool call queued, are.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-023, ARCH-069
async fn an_idle_engine_and_its_own_inventory_are_not_work() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    let rig = Rig::new(&env);
    let lifecycle = Lifecycle::new(FakeClock::new(), IDLE_EXIT_AFTER);
    lifecycle.add_blocker(rig.jobs.clone());
    let watch = rig.engines.outside_watch();
    lifecycle.add_blocker(watch.clone());
    rig.ready().await;
    rig.engines.poll_outside().await;
    assert!(
        !lifecycle.has_work(),
        "an attached, ready engine is no work"
    );

    let outside = fake.add_outside_prompt(true, None);
    rig.engines.poll_outside().await;
    assert!(
        lifecycle.has_work(),
        "an outside prompt being watched is work"
    );
    fake.release(&outside);
    let deadline = Instant::now() + DEADLINE;
    while watch.any() {
        assert!(Instant::now() < deadline, "the outside prompt never ended");
        tokio::time::sleep(POLL).await;
        rig.engines.poll_outside().await;
    }
    assert!(!lifecycle.has_work(), "an ended outside prompt is no work");

    // The core's own inventory, running while ComfyUI is slow to answer it.
    fake.hang_http(true);
    let own = rig
        .jobs
        .submit(&rig.caller(), inventory::inventory_spec(1))
        .await
        .unwrap()
        .job_id;
    let deadline = Instant::now() + DEADLINE;
    while rig.summary(&own).await.status != JobStatus::Running {
        assert!(Instant::now() < deadline, "the inventory never ran");
        tokio::time::sleep(POLL).await;
    }
    assert!(
        rig.jobs.busy(),
        "the core's own inventory keeps the core up"
    );
    assert!(
        !lifecycle.has_work(),
        "the core's own inventory is no work to stop"
    );

    // A job a tool call queued behind it is.
    let mut tool = rig.caller();
    tool.origin = Some(JobOrigin {
        tool: "test.inventory".into(),
        arguments: json!({}),
    });
    let queued = rig
        .jobs
        .submit(&tool, inventory::inventory_spec(1))
        .await
        .unwrap()
        .job_id;
    assert!(lifecycle.has_work(), "a job a tool call queued is work");

    fake.hang_http(false);
    rig.done(&own).await;
    rig.done(&queued).await;
}

/// Drives the paused runtime until `pred` holds (a task that never stops yielding keeps the
/// clock from advancing on its own while real sockets are awaited).
async fn until(what: &str, pred: impl Fn() -> bool) {
    let deadline = Instant::now() + DEADLINE;
    while !pred() {
        assert!(Instant::now() < deadline, "{what}: not within {DEADLINE:?}");
        tokio::task::yield_now().await;
    }
}

/// Lets the paused runtime read the answers in flight (a pause of 200 ms of wall time, with the
/// clock standing still).
async fn settle() {
    let until = Instant::now() + Duration::from_millis(200);
    while Instant::now() < until {
        tokio::task::yield_now().await;
    }
}

#[tokio::test(start_paused = true)] // spec: ARCH-069
async fn outside_jobs_are_polled_every_2_seconds() {
    // Never idle, so the paused clock moves only by `advance`.
    tokio::spawn(async {
        loop {
            tokio::task::yield_now().await;
        }
    });
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    let rig = Rig::new(&env);
    // Ready at the supervisor's first look, with no time passed.
    let deadline = Instant::now() + DEADLINE;
    while rig.comfy().await.state != EngineState::Ready {
        assert!(Instant::now() < deadline, "the engine never became ready");
        tokio::task::yield_now().await;
    }
    let start = tokio::time::Instant::now();
    let polls = |path: &'static str| {
        let fake = &fake;
        move || {
            fake.requests()
                .iter()
                .filter(|r| r.method == "GET" && r.path == path)
                .count()
        }
    };
    let (queue, jobs) = (polls("/api/queue"), polls("/api/jobs"));
    rig.engines.observe();
    until("the first poll", || queue() == 1 && jobs() == 1).await;
    settle().await;
    for step in 1..=9u32 {
        tokio::time::advance(Duration::from_millis(500)).await;
        let want = 1 + (step / 4) as usize;
        until(&format!("the polls at {} ms", step * 500), || {
            queue() == want && jobs() == want
        })
        .await;
        // The poll's answers are read before the clock moves on.
        settle().await;
    }
    for _ in 0..1000 {
        tokio::task::yield_now().await;
    }
    assert_eq!(start.elapsed(), Duration::from_millis(4500));
    assert_eq!(
        (queue(), jobs()),
        (3, 3),
        "4.5 s after ready: polls at 0, 2 and 4 s"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-069, CORE-123
async fn suite_jobs_wait_for_outside_prompts() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    let outside = fake.add_outside_prompt(true, None);
    let rig = Rig::new(&env);
    rig.ready().await;
    rig.engines.poll_outside().await;

    let id = rig.submit(graph_with(json!({}))).await;
    for _ in 0..5 {
        rig.engines.poll_outside().await;
        let job = rig.summary(&id).await;
        assert_eq!(job.status, JobStatus::Queued, "{job:?}");
        assert_eq!(job.substatus.as_deref(), Some("waiting"), "{job:?}");
        tokio::time::sleep(POLL).await;
    }
    assert!(posted(&fake).is_empty(), "the suite job did not wait");

    fake.release(&outside);
    let deadline = Instant::now() + DEADLINE;
    while posted(&fake).is_empty() {
        assert!(Instant::now() < deadline, "the suite job was never posted");
        rig.engines.poll_outside().await;
        tokio::time::sleep(POLL).await;
    }
    assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
    assert_eq!(posted(&fake).len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-057, CORE-093
async fn outside_paid_prompt_records_unattributed_usage() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    fake.set_object_info(object_info(json!({"OpenAIImageNode": {"api_node": true}})));
    let graph = json!({"1": {"class_type": "OpenAIImageNode", "inputs": {"prompt": "x"}}});
    let outside = fake.add_outside_prompt(true, Some(graph));
    let rig = Rig::new(&env);
    rig.ready().await;
    rig.engines.poll_outside().await;
    assert!(rig.drafts.all().is_empty(), "recorded once its end is seen");

    fake.release(&outside);
    let deadline = Instant::now() + DEADLINE;
    while rig.drafts.all().is_empty() {
        assert!(Instant::now() < deadline, "no usage draft");
        rig.engines.poll_outside().await;
        tokio::time::sleep(POLL).await;
    }
    for _ in 0..3 {
        rig.engines.poll_outside().await;
    }
    let drafts = rig.drafts.all();
    assert_eq!(
        drafts.len(),
        1,
        "the same prompt adds no second draft: {drafts:?}"
    );
    let d = &drafts[0];
    assert_eq!(d.route, "comfy-partner");
    assert_eq!(d.attribution, Attribution::Unattributed);
    assert_eq!(d.est_cost, None);
    assert_eq!(d.status, UsageStatus::Succeeded, "from what was observed");
    assert!(d.latency_ms.is_some(), "{d:?}");
    assert_eq!(
        d.raw_usage.as_ref().unwrap()["partner_nodes"],
        json!(["OpenAIImageNode"])
    );
}

// ---------------------------------------------------------------------------------------------
// The environment capture and the model inventory (CORE-130, ARCH-060).
// ---------------------------------------------------------------------------------------------

#[test] // spec: CORE-130
fn environment_capture_has_versions_and_node_revisions() {
    let env = TestEnv::new();
    let root = env.root().join("comfy");
    let repo = root.join("custom_nodes").join("pack-git");
    let versioned = root.join("custom_nodes").join("pack-pyproject");
    lil_testkit::files::write_file(&repo.join("__init__.py"), b"");
    env.git_init(&repo);
    let commit = env.git(&repo, &["rev-parse", "HEAD"]).trim().to_string();
    lil_testkit::files::write_file(
        &versioned.join("pyproject.toml"),
        b"[project]\nname = \"pack\"\nversion = \"1.2.3\"\n",
    );
    let stats = json!({"system": {"comfyui_version": "0.42.1"}});
    let captured = environment::capture(
        stats.clone(),
        Some("595.10".into()),
        Some(&root),
        "2026-10-19T00:00:00Z".into(),
    );
    assert_eq!(captured.system_stats, stats);
    assert_eq!(captured.driver.as_deref(), Some("595.10"));
    assert_eq!(
        captured.nodes,
        [
            ("pack-git".to_string(), Some(commit), None),
            (
                "pack-pyproject".to_string(),
                None,
                Some("1.2.3".to_string())
            ),
        ]
    );
}

/// The real probe, counting the files it opens to read.
#[derive(Debug, Default)]
struct CountingProbe(AtomicUsize);

impl Probe for CountingProbe {
    fn identity(&self, path: &Path) -> std::io::Result<FileIdentity> {
        SystemProbe.identity(path)
    }

    fn volume_info(&self, path: &Path) -> std::io::Result<VolumeInfo> {
        SystemProbe.volume_info(path)
    }

    fn open_read(&self, path: &Path) -> std::io::Result<std::fs::File> {
        self.0.fetch_add(1, Ordering::SeqCst);
        SystemProbe.open_read(path)
    }
}

/// Sets `path`'s modification time one hour later.
#[allow(clippy::disallowed_methods)]
fn touch_later(path: &Path) {
    let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    let mtime = file.metadata().unwrap().modified().unwrap();
    file.set_modified(mtime + Duration::from_secs(3600))
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130
async fn model_hashes_are_cached_by_path_size_mtime_and_file_id() {
    let env = TestEnv::new();
    let states =
        StateRegistry::open(&env.env, Arc::new(|what: &str| panic!("fatal: {what}"))).unwrap();
    let models = env.root().join("comfy").join("models");
    lil_testkit::files::write_file(&models.join(r"checkpoints\a.safetensors"), b"aaaa");
    lil_testkit::files::write_file(&models.join(r"loras\b.gguf"), b"bbbb");
    lil_testkit::files::write_file(&models.join(r"loras\notes.txt"), b"not a model");
    let probe = Arc::new(CountingProbe::default());
    let scan = |p: &Arc<CountingProbe>| {
        let p: Arc<dyn Probe> = p.clone();
        inventory::scan(
            &models,
            &NO_FOLDERS,
            p,
            states.suite_db(),
            Arc::new(|| false),
        )
    };

    let first = scan(&probe).await.unwrap().files;
    assert_eq!(
        probe.0.load(Ordering::SeqCst),
        2,
        "each model file read once"
    );
    let paths: Vec<&str> = first.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, [r"checkpoints\a.safetensors", r"loras\b.gguf"]);
    assert_eq!(
        first[0].sha256.as_deref(),
        Some(lil_testkit::files::sha256_bytes(b"aaaa").as_str())
    );

    let counting = Arc::new(CountingProbe::default());
    let second = scan(&counting).await.unwrap().files;
    assert_eq!(
        counting.0.load(Ordering::SeqCst),
        0,
        "nothing changed: no byte read"
    );
    assert_eq!(second, first);

    touch_later(&models.join(r"loras\b.gguf"));
    let counting = Arc::new(CountingProbe::default());
    let third = scan(&counting).await.unwrap().files;
    assert_eq!(
        counting.0.load(Ordering::SeqCst),
        1,
        "only the touched file"
    );
    assert_eq!(third, first);
}

/// A default workspace whose `registry/models.yaml` names `sha256` as `zimage-turbo`.
fn registry_naming(env: &TestEnv, sha256: &str) {
    let ws = env.make_workspace("models");
    lil_testkit::files::write_file(
        &ws.join(r"registry\models.yaml"),
        format!(
            "- id: zimage-turbo\n  name: Z-Image Turbo\n  files:\n    - {{path: ComfyUI/models/diffusion_models/z.safetensors, sha256: \"{sha256}\"}}\n- id: no-name\n  files:\n    - {{path: n, sha256: \"{}\"}}\n",
            "0".repeat(64)
        )
        .as_bytes(),
    );
    env.register_workspace(&ws, true);
}

/// A panel that follows `engines` learns of a new inventory and a kept capture from the topic
/// alone, without knowing the job that made them: the last `status` event carries the inventory.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130, CORE-164
async fn engines_topic_says_when_the_inventory_and_the_capture_are_kept() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    lil_testkit::files::write_file(&fake.root().join(r"models\x.safetensors"), b"xxxx");
    let rig = Rig::new(&env);
    let (tx, mut rx) = tokio::sync::mpsc::channel(256);
    rig.events.attach(1, tx);
    rig.events
        .subscribe(1, &["engines".to_string()], &BTreeMap::new())
        .await;
    rig.ready().await;
    let job = rig.observed().await;
    assert_eq!(job.status, JobStatus::Succeeded);

    // What followed the engine becoming ready: the capture's status, then the inventory's.
    let mut seen: Vec<Value> = Vec::new();
    let deadline = Instant::now() + DEADLINE;
    while !seen.iter().any(|d| !d["engine"]["inventory"].is_null()) {
        assert!(
            Instant::now() < deadline,
            "no status event with the inventory: {seen:?}"
        );
        if let Ok(Some(line)) = tokio::time::timeout(POLL, rx.recv()).await {
            let line: Value = serde_json::from_str(&line).unwrap();
            if line["params"]["topic"] == "engines" {
                seen.push(line["params"]["data"].clone());
            }
        }
    }
    let inventory = seen.last().unwrap();
    assert_eq!(inventory["kind"], "status", "{inventory}");
    assert_eq!(inventory["engine"]["inventory"]["models"], 1, "{inventory}");
    // The panel's models.report read waits on this: the table names a models folder.
    assert_eq!(inventory["engine"]["models_root_set"], true, "{inventory}");
    assert!(rig.comfy().await.models_root_set);
    let refreshed = &inventory["engine"]["inventory"]["refreshed"];
    assert_eq!(
        refreshed,
        &json!(rig.comfy().await.inventory.unwrap().refreshed)
    );
    let view = environment::environment(&rig.engines).await.unwrap();
    assert_eq!(view.captures.len(), 1, "the capture is kept");
    // The capture said so before it, while the hashing still had to run: the one `status` that
    // repeats the one before it. The catalogue's and the inventory's each change something.
    let ready = seen
        .iter()
        .position(|d| d["engine"]["state"] == "ready")
        .expect("ready");
    let statuses: Vec<&Value> = seen[ready..]
        .iter()
        .filter(|d| d["kind"] == "status")
        .collect();
    let repeats = statuses
        .windows(2)
        .filter(|w| w[0]["engine"] == w[1]["engine"])
        .count();
    assert_eq!(repeats, 1, "one status for the kept capture: {statuses:?}");
    rig.close().await;

    // An [engines.comfyui] table with no root names no models folder.
    let env = TestEnv::new();
    attach(&env, &fake, false);
    let rig = Rig::new(&env);
    assert!(!rig.comfy().await.models_root_set);
    rig.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-060, CORE-130
async fn inventory_names_are_trusted_only_when_matched_by_hash() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    let models = fake.root().join("models");
    lil_testkit::files::write_file(&models.join(r"diffusion_models\z.safetensors"), b"zzzz");
    lil_testkit::files::write_file(&models.join("x.safetensors"), b"xxxx");
    let known = lil_testkit::files::sha256_bytes(b"zzzz");
    registry_naming(&env, &format!("sha256:{known}"));
    let rig = Rig::new(&env);
    rig.ready().await;

    let job = rig.observed().await;
    let result = job.result.expect("the inventory's result");
    let models = result.structured["models"].as_array().unwrap().clone();
    let trusted = models
        .iter()
        .find(|m| m.get("model_id").is_some())
        .expect("the matched file");
    assert_eq!(
        trusted,
        &json!({"model_id": "zimage-turbo", "model_name": "Z-Image Turbo", "size": 4,
                "sha256": known})
    );
    let other = models
        .iter()
        .find(|m| m.get("model_id").is_none())
        .expect("the other file");
    assert_eq!(
        other,
        &json!({"name": "x.safetensors", "size": 4, "untrusted": true,
                "sha256": lil_testkit::files::sha256_bytes(b"xxxx")})
    );
    assert_eq!(models.len(), 2);
    assert!(result.structured["environment"]["system_stats"].is_object());
    let status = rig.comfy().await;
    assert_eq!(status.inventory.map(|i| i.models), Some(2));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130
async fn inventory_matches_registry_by_sha256() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    lil_testkit::files::write_file(&fake.root().join(r"models\loras\y.safetensors"), b"yy");
    registry_naming(
        &env,
        &lil_testkit::files::sha256_bytes(b"yy").to_ascii_uppercase(),
    );
    let rig = Rig::new(&env);
    rig.ready().await;
    let job = rig.observed().await;
    let models = &job.result.unwrap().structured["models"];
    assert_eq!(models[0]["model_id"], "zimage-turbo", "{models}");
    // An entry with no name is named by its id.
    let files = vec![ModelFile {
        path: "n.safetensors".into(),
        dir: None,
        hidden: false,
        size: 1,
        sha256: Some("0".repeat(64)),
        family: None,
        file_key: None,
    }];
    let registry = lil_schema::engine_files::read_models_yaml(&format!(
        "- id: no-name\n  files:\n    - {{sha256: \"{}\"}}\n",
        "0".repeat(64)
    ))
    .unwrap();
    assert_eq!(
        inventory::model_entries(&files, &registry)[0]["model_name"],
        "no-name"
    );
}

// ---------------------------------------------------------------------------------------------
// Graph checks before the POST (CORE-018, ARCH-057).
// ---------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-057, CORE-018
async fn partner_nodes_refusal_names_the_classes() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    fake.set_object_info(object_info(json!({
        "OpenAIImageNode": {"api_node": true},
        "KlingNode": {"api_node": true},
    })));
    let rig = Rig::new(&env);
    rig.ready().await;
    let id = rig
        .submit(graph_with(json!({
            "3": {"class_type": "OpenAIImageNode", "inputs": {}},
            "4": {"class_type": "KlingNode", "inputs": {}},
            "5": {"class_type": "KSampler", "inputs": {}},
        })))
        .await;
    let done = rig.done(&id).await;
    assert_eq!(done.status, JobStatus::Failed, "{done:?}");
    let error = done.error.unwrap();
    assert_eq!(error.code, "comfyui.partner_nodes");
    let detail = error.detail.unwrap();
    assert!(detail.untrusted);
    assert_eq!(detail.text, "KlingNode, OpenAIImageNode");
    assert!(posted(&fake).is_empty(), "no POST /prompt");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-057, CORE-093
async fn suite_jobs_with_partner_nodes_are_refused_until_plan_6b() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    fake.set_object_info(object_info(json!({"OpenAIImageNode": {"api_node": true}})));
    let rig = Rig::new(&env);
    rig.ready().await;
    // Even a job marked as paid work (`external_side_effects`) is refused in plan 3.
    let mut spec = prompt_spec(
        json!({"graph": graph_with(json!({"3": {"class_type": "OpenAIImageNode", "inputs": {}}}))}),
        Priority::Agent,
        "test",
        None,
        60,
    );
    spec.external_side_effects = true;
    let id = rig.jobs.submit(&rig.caller(), spec).await.unwrap().job_id;
    let done = rig.done(&id).await;
    assert_eq!(done.error.unwrap().code, "comfyui.partner_nodes");
    assert!(posted(&fake).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-018
async fn missing_model_files_fail_before_the_post() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    lil_testkit::files::write_file(
        &fake.root().join(r"models\checkpoints\sub\a.safetensors"),
        b"a",
    );
    let rig = Rig::new(&env);
    rig.ready().await;
    rig.observed().await;

    let id = rig
        .submit(graph_with(json!({
            "3": {"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": "sub/a.safetensors"}},
            "4": {"class_type": "LoraLoader", "inputs": {"lora_name": "gone.safetensors"}},
        })))
        .await;
    let done = rig.done(&id).await;
    assert_eq!(done.status, JobStatus::Failed, "{done:?}");
    let error = done.error.unwrap();
    assert_eq!(error.code, "comfyui.execution_failed");
    let detail = error.detail.clone().unwrap();
    assert!(detail.untrusted);
    assert_eq!(detail.text, "gone.safetensors");
    let hint = error.fix.unwrap().agent_hint.unwrap();
    assert_eq!(
        (hint.tool.as_str(), hint.arguments),
        ("engines.status", json!({}))
    );
    assert!(posted(&fake).is_empty(), "no POST /prompt");

    let id = rig
        .submit(graph_with(json!({
            "3": {"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": "sub/a.safetensors"}},
            "4": {"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": "A.SAFETENSORS"}},
        })))
        .await;
    assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
    assert_eq!(posted(&fake).len(), 1);
}

/// A graph naming a model file nobody has.
fn gone_graph() -> Value {
    graph_with(json!({
        "3": {"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": "gone.safetensors"}},
    }))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-018
async fn model_check_is_skipped_without_a_refreshed_inventory_or_with_an_unread_paths_file() {
    // No inventory refreshed yet.
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    let rig = Rig::new(&env);
    rig.ready().await;
    let id = rig.submit(gone_graph()).await;
    assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
    assert_eq!(posted(&fake).len(), 1, "no inventory: posted");
    drop(rig);

    // `root` unknown.
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, false);
    let rig = Rig::new(&env);
    rig.ready().await;
    rig.observed().await;
    let id = rig.submit(gone_graph()).await;
    assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
    assert_eq!(posted(&fake).len(), 1, "no root: posted");
    drop(rig);

    // An `<root>\extra_model_paths.yaml` that can't be read: models may live elsewhere.
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    lil_testkit::files::write_file(&fake.root().join("extra_model_paths.yaml"), b"- a list\n");
    let rig = Rig::new(&env);
    rig.ready().await;
    rig.observed().await;
    let id = rig.submit(gone_graph()).await;
    assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
    assert_eq!(posted(&fake).len(), 1, "unread paths file: posted");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-018
async fn network_nodes_are_not_refused() {
    // Owner decision, 2026-10-18: a node that reaches the network but isn't a partner node runs.
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    fake.set_object_info(object_info(
        json!({"CivitaiDiscoveryHubNode": {"api_node": false}}),
    ));
    let rig = Rig::new(&env);
    rig.ready().await;
    let id = rig
        .submit(graph_with(json!({
            "3": {"class_type": "CivitaiDiscoveryHubNode", "inputs": {"query": "x"}},
        })))
        .await;
    let done = rig.done(&id).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    assert_eq!(posted(&fake).len(), 1);
}

// ---------------------------------------------------------------------------------------------
// Outside prompts, the model inventory and the command line at their edges.
// ---------------------------------------------------------------------------------------------

/// A graph with one partner node, and object info that marks it.
fn paid_outside(fake: &FakeComfy) -> String {
    fake.set_object_info(object_info(json!({"OpenAIImageNode": {"api_node": true}})));
    let graph = json!({"1": {"class_type": "OpenAIImageNode", "inputs": {"prompt": "x"}}});
    fake.add_outside_prompt(true, Some(graph))
}

/// Polls until `drafts` holds `n` drafts.
async fn drafts_reach(rig: &Rig, n: usize) {
    let deadline = Instant::now() + DEADLINE;
    while rig.drafts.all().len() < n {
        assert!(
            Instant::now() < deadline,
            "not {n} drafts: {:?}",
            rig.drafts.all()
        );
        rig.engines.poll_outside().await;
        tokio::time::sleep(POLL).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-057, CORE-093
async fn outside_paid_prompt_is_recorded_once_across_a_core_restart() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    let outside = paid_outside(&fake);
    let drafts = Arc::new(Drafts::default());
    let first = Rig::with_drafts(&env, drafts.clone());
    first.ready().await;
    first.engines.poll_outside().await;
    // The core stops while it runs: nothing is recorded yet (ruling P3-R27).
    first.engines.stop_engines_step().run().await;
    assert!(drafts.all().is_empty(), "{:?}", drafts.all());
    first.close().await;

    let second = Rig::with_drafts(&env, drafts.clone());
    second.ready().await;
    second.engines.poll_outside().await;
    assert!(drafts.all().is_empty(), "still running");
    fake.release(&outside);
    drafts_reach(&second, 1).await;
    for _ in 0..3 {
        second.engines.poll_outside().await;
    }
    let all = drafts.all();
    assert_eq!(all.len(), 1, "one line per prompt: {all:?}");
    assert_eq!(all[0].status, UsageStatus::Succeeded);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-057, CORE-093
async fn outside_paid_prompt_seen_before_a_crash_is_recorded_after_it() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    let outside = paid_outside(&fake);
    let drafts = Arc::new(Drafts::default());
    let first = Rig::with_drafts(&env, drafts.clone());
    first.ready().await;
    first.engines.poll_outside().await;
    // A crash: no shutdown step runs.
    first.close().await;
    // It ends before the next core first looks.
    fake.release(&outside);
    let client = lil_core::engines::comfyui::ComfyClient::new(&fake.url()).unwrap();
    let deadline = Instant::now() + DEADLINE;
    while client.history(&outside).await.unwrap().is_none() {
        assert!(Instant::now() < deadline, "the outside prompt never ended");
        tokio::time::sleep(POLL).await;
    }

    let second = Rig::with_drafts(&env, drafts.clone());
    second.ready().await;
    second.engines.poll_outside().await;
    let all = drafts.all();
    assert_eq!(
        all.len(),
        1,
        "recorded by the next core's first poll: {all:?}"
    );
    assert_eq!(
        all[0].status,
        UsageStatus::Succeeded,
        "from what it reports"
    );
    for _ in 0..3 {
        second.engines.poll_outside().await;
    }
    assert_eq!(drafts.all().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-069, ARCH-057
async fn outside_prompts_with_the_suites_client_id_are_still_outside() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    fake.set_object_info(object_info(json!({"OpenAIImageNode": {"api_node": true}})));
    let rig = Rig::new(&env);
    rig.ready().await;
    let id = rig.submit(graph_with(json!({}))).await;
    assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
    let client_id = posted(&fake)[0]["client_id"].as_str().unwrap().to_string();

    // Anyone can read the client id from /queue and post with it.
    fake.hold_prompts(true);
    let spoof = "00000000-0000-4000-8000-00000000abcd";
    lil_core::engines::comfyui::ComfyClient::new(&fake.url())
        .unwrap()
        .with_client_id(client_id)
        .submit(
            spoof,
            &json!({"1": {"class_type": "OpenAIImageNode", "inputs": {}}}),
            "taesd",
            "t_spoof",
        )
        .await
        .unwrap();
    rig.engines.poll_outside().await;
    assert_eq!(
        rig.engines.outside_watch().running(),
        1,
        "counted as outside"
    );
    fake.release(spoof);
    drafts_reach(&rig, 1).await;
    assert_eq!(
        rig.drafts.all()[0].raw_usage.as_ref().unwrap()["prompt_id"],
        spoof
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-069
async fn deeply_nested_outside_json_is_still_counted() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    // 140 levels: past serde's limit of 128, well within what ComfyUI accepts.
    let mut deep = json!(1);
    for _ in 0..140 {
        deep = json!([deep]);
    }
    let graph = json!({"1": {"class_type": "EmptyImage", "inputs": {"x": deep}}});
    let outside = fake.add_outside_prompt(true, Some(graph));
    let rig = Rig::new(&env);
    rig.ready().await;
    rig.engines.poll_outside().await;
    assert_eq!(
        rig.engines.outside_watch().running(),
        1,
        "the deep prompt is seen"
    );
    let id = rig.submit(graph_with(json!({}))).await;
    rig.engines.poll_outside().await;
    assert_eq!(rig.summary(&id).await.substatus.as_deref(), Some("waiting"));
    fake.release(&outside);
    let deadline = Instant::now() + DEADLINE;
    while !rig.summary(&id).await.status.is_final() {
        assert!(Instant::now() < deadline, "the suite job never ran");
        rig.engines.poll_outside().await;
        tokio::time::sleep(POLL).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130
async fn a_model_hash_is_cancelled_between_chunks() {
    let env = TestEnv::new();
    let states =
        StateRegistry::open(&env.env, Arc::new(|what: &str| panic!("fatal: {what}"))).unwrap();
    let models = env.root().join("comfy").join("models");
    lil_testkit::files::write_file(&models.join("big.safetensors"), &vec![7u8; 3 << 20]);
    let asked = Arc::new(AtomicUsize::new(0));
    let counter = asked.clone();
    // Asked once before the file, then before each 1 MiB chunk: cancelled in the second.
    let cancelled: inventory::Cancelled =
        Arc::new(move || counter.fetch_add(1, Ordering::SeqCst) >= 2);
    let probe: Arc<dyn Probe> = Arc::new(CountingProbe::default());
    let got = inventory::scan(
        &models,
        &NO_FOLDERS,
        probe.clone(),
        states.suite_db(),
        cancelled,
    )
    .await;
    assert_eq!(got, Err(inventory::ScanError::Cancelled));
    assert_eq!(asked.load(Ordering::SeqCst), 3, "stopped inside the file");
    // Nothing half-hashed was kept: the next scan hashes it.
    let counting = Arc::new(CountingProbe::default());
    let p: Arc<dyn Probe> = counting.clone();
    let files = inventory::scan(
        &models,
        &NO_FOLDERS,
        p,
        states.suite_db(),
        Arc::new(|| false),
    )
    .await
    .unwrap()
    .files;
    assert_eq!(counting.0.load(Ordering::SeqCst), 1);
    assert!(files[0].sha256.is_some());
}

/// A junction at `link` to the folder `target` (no privilege needed).
#[allow(clippy::disallowed_methods)]
fn junction(link: &Path, target: &Path) {
    lil_platform::fs::create_junction(link, target)
        .unwrap_or_else(|e| panic!("cannot create a junction at {}: {e}", link.display()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130
async fn a_linked_folder_that_loops_lists_each_model_once() {
    let env = TestEnv::new();
    let states =
        StateRegistry::open(&env.env, Arc::new(|what: &str| panic!("fatal: {what}"))).unwrap();
    let models = env.root().join("comfy").join("models");
    lil_testkit::files::write_file(&models.join(r"checkpoints\a.safetensors"), b"a");
    junction(&models.join("loop"), &models);
    let counting = Arc::new(CountingProbe::default());
    let p: Arc<dyn Probe> = counting.clone();
    let files = inventory::scan(
        &models,
        &NO_FOLDERS,
        p,
        states.suite_db(),
        Arc::new(|| false),
    )
    .await
    .unwrap()
    .files;
    let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, [r"checkpoints\a.safetensors"]);
    assert_eq!(counting.0.load(Ordering::SeqCst), 1, "hashed once");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-018
async fn a_model_added_after_the_inventory_is_found() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    let rig = Rig::new(&env);
    rig.ready().await;
    rig.observed().await;
    // Downloaded while ComfyUI runs: ComfyUI finds it without a restart, and so does the check.
    lil_testkit::files::write_file(&fake.root().join(r"models\loras\new.safetensors"), b"n");
    let id = rig
        .submit(graph_with(json!({
            "3": {"class_type": "LoraLoader", "inputs": {"lora_name": "new.safetensors"}},
        })))
        .await;
    assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
    assert_eq!(posted(&fake).len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-018
async fn model_check_is_skipped_when_comfyui_runs_with_other_model_paths() {
    // On ComfyUI's own command line (ComfyUI Desktop starts with `--base-directory`).
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    fake.set_argv(&["main.py", "--base-directory", "D:\\elsewhere"]);
    let rig = Rig::new(&env);
    rig.ready().await;
    rig.observed().await;
    let id = rig.submit(gone_graph()).await;
    assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
    assert_eq!(posted(&fake).len(), 1, "argv: posted");
    drop(rig);

    // In `extra_args`.
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    env.suite_toml_set("[engines.comfyui]\nextra_args = ['--models-directory=m']\n");
    let rig = Rig::new(&env);
    rig.ready().await;
    rig.observed().await;
    let id = rig.submit(gone_graph()).await;
    assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
    assert_eq!(posted(&fake).len(), 1, "extra_args: posted");
}

#[test] // spec: ARCH-060
fn secret_looking_command_line_values_are_blanked() {
    let stats = json!({"system": {"argv": ["main.py", "--api-key", "s3cr3t",
        "--auth-token=t0k", "--disable-auth", "--port", "8188"]}});
    let captured = environment::capture(stats, None, None, "2026-10-19T00:00:00Z".into());
    assert_eq!(
        captured.system_stats["system"]["argv"],
        json!([
            "main.py",
            "--api-key",
            "…",
            "--auth-token=…",
            "--disable-auth",
            "--port",
            "8188"
        ])
    );
}

// ---------------------------------------------------------------------------------------------
// Outside prompts ComfyUI doesn't know, forgets, or gives an unsafe id.
// ---------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-057, CORE-093
async fn outside_paid_prompt_unknown_to_comfyui_is_recorded_pending() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    paid_outside(&fake);
    let drafts = Arc::new(Drafts::default());
    let first = Rig::with_drafts(&env, drafts.clone());
    first.ready().await;
    first.engines.poll_outside().await;
    first.close().await;
    // ComfyUI restarts and forgets it: its outcome is never seen.
    fake.restart(0);
    let second = Rig::with_drafts(&env, drafts.clone());
    second.ready().await;
    for _ in 0..4 {
        second.engines.poll_outside().await;
    }
    let all = drafts.all();
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!(all[0].status, UsageStatus::Pending);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-069
async fn the_poll_reads_the_newest_jobs_and_forgets_what_comfyui_forgot() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    fake.add_outside_prompt(true, None);
    let rig = Rig::new(&env);
    rig.ready().await;
    rig.engines.poll_outside().await;
    let listed: Vec<String> = fake
        .requests()
        .into_iter()
        .filter(|r| r.method == "GET" && r.path == "/api/jobs")
        .map(|r| r.query)
        .collect();
    assert!(
        listed
            .iter()
            .all(|q| q.contains("limit=100") && q.contains("sort_order=desc")),
        "{listed:?}"
    );
    let watch = rig.engines.outside_watch();
    assert!(watch.known_count() > 0);
    fake.restart(0);
    rig.engines.poll_outside().await;
    assert_eq!(watch.known_count(), 0, "pruned to what ComfyUI still lists");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-069, CORE-120
async fn an_earlier_runs_prompt_named_by_an_open_job_is_never_outside() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    fake.hold_prompts(true);
    let first = Rig::new(&env);
    first.ready().await;
    let id = first.submit(graph_with(json!({}))).await;
    let deadline = Instant::now() + DEADLINE;
    while posted(&fake).is_empty() {
        assert!(Instant::now() < deadline, "never posted");
        tokio::time::sleep(POLL).await;
    }
    // The core dies with its prompt in ComfyUI and its row open; no recovery has run.
    first.close().await;
    let second = Rig::new(&env);
    second.ready().await;
    second.engines.poll_outside().await;
    assert_eq!(
        second.engines.outside_watch().running(),
        0,
        "job {id}'s own prompt is the suite's"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-060
async fn an_outside_prompt_id_stays_one_path_segment() {
    let fake = FakeComfy::start();
    let client = lil_core::engines::comfyui::ComfyClient::new(&fake.url()).unwrap();
    // ComfyUI takes any prompt id from an outside client; asked about, it can't change the
    // request.
    assert_eq!(client.job_detail("x/../system_stats?y#z").await, Ok(None));
    assert_eq!(client.job_detail("..").await, Ok(None));
    let paths: Vec<String> = fake
        .requests()
        .into_iter()
        .filter(|r| r.path.starts_with("/api/jobs/"))
        .map(|r| format!("{}?{}", r.path, r.query))
        .collect();
    assert_eq!(paths, ["/api/jobs/x%2F..%2Fsystem_stats%3Fy%23z?"]);
}

// ---------------------------------------------------------------------------------------------
// Plan 4a: the model inventory report (CORE-164) and the stored environment captures (CORE-130).
// ---------------------------------------------------------------------------------------------

/// A safetensors file: the 8-byte little-endian header length, then the JSON header.
fn safetensors(header: &Value) -> Vec<u8> {
    let json = header.to_string();
    let mut bytes = (json.len() as u64).to_le_bytes().to_vec();
    bytes.extend_from_slice(json.as_bytes());
    bytes
}

/// A GGUF version 3 file whose only key is `general.architecture` = `family`.
fn gguf(family: &str) -> Vec<u8> {
    let mut bytes = b"GGUF".to_vec();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(&0u64.to_le_bytes());
    bytes.extend_from_slice(&1u64.to_le_bytes());
    let key = b"general.architecture";
    bytes.extend_from_slice(&(key.len() as u64).to_le_bytes());
    bytes.extend_from_slice(key);
    bytes.extend_from_slice(&8u32.to_le_bytes());
    bytes.extend_from_slice(&(family.len() as u64).to_le_bytes());
    bytes.extend_from_slice(family.as_bytes());
    bytes
}

/// The real probe, keeping the path of every file it opens to read.
#[derive(Debug, Default)]
struct OpenedProbe(Mutex<Vec<String>>);

impl OpenedProbe {
    fn opened(&self) -> Vec<String> {
        let mut names: Vec<String> = self.0.lock().unwrap().clone();
        names.sort();
        names
    }
}

impl Probe for OpenedProbe {
    fn identity(&self, path: &Path) -> std::io::Result<FileIdentity> {
        SystemProbe.identity(path)
    }

    fn volume_info(&self, path: &Path) -> std::io::Result<VolumeInfo> {
        SystemProbe.volume_info(path)
    }

    fn open_read(&self, path: &Path) -> std::io::Result<std::fs::File> {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        self.0.lock().unwrap().push(name);
        SystemProbe.open_read(path)
    }
}

/// The `states` of a report entry, sorted.
fn states_of(entry: &Value) -> Vec<String> {
    let mut states: Vec<String> = entry["states"]
        .as_array()
        .unwrap_or_else(|| panic!("no states: {entry}"))
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    states.sort();
    states
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-164, ARCH-060
async fn models_report_states() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    let models = fake.root().join("models");
    let with_family = safetensors(&json!({"__metadata__": {"modelspec.architecture": "arch-x"}}));
    let plain = safetensors(&json!({"__metadata__": {}}));
    let known = safetensors(&json!({"__metadata__": {"ss_base_model_version": "base-y"}}));
    lil_testkit::files::write_file(&models.join(r"checkpoints\a.safetensors"), &with_family);
    lil_testkit::files::write_file(
        &models.join(r"checkpoints\a_copy.safetensors"),
        &with_family,
    );
    lil_testkit::files::write_file(&models.join(r"loras\plain.safetensors"), &plain);
    lil_testkit::files::write_file(&models.join(r"loras\known.safetensors"), &known);
    // Another path to the same file: one file, so no duplicate.
    hard_link(
        &models.join(r"loras\known.safetensors"),
        &models.join(r"links\known_link.safetensors"),
    );
    let known_sha = lil_testkit::files::sha256_bytes(&known);
    let absent = "ab".repeat(32);
    let ws = env.make_workspace("report");
    lil_testkit::files::write_file(
        &ws.join(r"registry\models.yaml"),
        format!(
            "- id: known-lora\n  name: Known LoRA\n  files:\n    - sha256: {known_sha}\n\
             - id: absent-model\n  files:\n    - sha256: {absent}\n"
        )
        .as_bytes(),
    );
    env.register_workspace(&ws, true);
    let before: Vec<(std::path::PathBuf, String)> = [
        r"checkpoints\a.safetensors",
        r"checkpoints\a_copy.safetensors",
        r"loras\plain.safetensors",
        r"loras\known.safetensors",
    ]
    .iter()
    .map(|p| (models.join(p), lil_testkit::sha256_file(&models.join(p))))
    .collect();

    let rig = Rig::new(&env);
    let empty = serde_json::to_value(
        lil_core::engines::comfyui::inventory::models_report(&rig.engines)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(empty["refreshed"], Value::Null, "{empty}");
    assert_eq!(empty["models"], json!([]), "{empty}");
    assert_eq!(empty["missing"], json!([]), "{empty}");
    assert_eq!(empty["registry"], "ok", "{empty}");
    rig.ready().await;
    rig.observed().await;
    // The inventory kept its environment capture.
    let view = environment::environment(&rig.engines).await.unwrap();
    assert_eq!(view.captures.len(), 1, "{view:?}");
    let report = serde_json::to_value(
        lil_core::engines::comfyui::inventory::models_report(&rig.engines)
            .await
            .unwrap(),
    )
    .unwrap();

    assert_eq!(report["root"], fake.root().to_str().unwrap(), "{report}");
    assert!(report["refreshed"].is_string(), "{report}");
    let entry = |path: &str| -> Value {
        report["models"]
            .as_array()
            .and_then(|m| m.iter().find(|e| e["path"] == path))
            .cloned()
            .unwrap_or_else(|| panic!("no {path} in {report}"))
    };
    for path in [
        r"checkpoints\a.safetensors",
        r"checkpoints\a_copy.safetensors",
    ] {
        let e = entry(path);
        assert_eq!(e["family"], "arch-x", "{e}");
        assert_eq!(states_of(&e), ["duplicate", "orphan"], "{e}");
        assert_eq!(e["untrusted"], true, "{e}");
        assert_eq!(e["sha256"], lil_testkit::files::sha256_bytes(&with_family));
    }
    let e = entry(r"loras\plain.safetensors");
    assert_eq!(e["family"], Value::Null, "{e}");
    assert_eq!(states_of(&e), ["orphan", "unknown_family"], "{e}");
    for path in [r"loras\known.safetensors", r"links\known_link.safetensors"] {
        let e = entry(path);
        assert_eq!(states_of(&e), Vec::<String>::new(), "{e}");
        assert_eq!(e["family"], "base-y", "{e}");
        assert_eq!(
            (&e["model_id"], &e["model_name"], &e["size"]),
            (
                &json!("known-lora"),
                &json!("Known LoRA"),
                &json!(known.len())
            )
        );
    }
    assert_eq!(report["registry"], "ok", "{report}");
    assert_eq!(report["models"].as_array().unwrap().len(), 5, "{report}");
    assert_eq!(
        report["missing"],
        json!([{"model_id": "absent-model", "sha256": absent}]),
        "{report}"
    );
    for (path, sha) in before {
        assert_eq!(
            lil_testkit::sha256_file(&path),
            sha,
            "{} changed",
            path.display()
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-164, CORE-130
async fn models_report_without_a_root_is_not_configured() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, false);
    let rig = Rig::new(&env);
    let refused = lil_core::engines::comfyui::inventory::models_report(&rig.engines)
        .await
        .unwrap_err();
    assert_eq!(refused.code, "engine.not_configured", "{refused:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-164, CORE-130
async fn families_are_cached_by_identity_and_read_once() {
    let env = TestEnv::new();
    let states =
        StateRegistry::open(&env.env, Arc::new(|what: &str| panic!("fatal: {what}"))).unwrap();
    let models = env.root().join("comfy").join("models");
    let st = safetensors(&json!({"__metadata__": {"modelspec.architecture": "arch-x"}}));
    lil_testkit::files::write_file(&models.join(r"checkpoints\a.safetensors"), &st);
    lil_testkit::files::write_file(&models.join(r"text\b.gguf"), &gguf("arch-g"));
    let scan = |p: &Arc<OpenedProbe>| {
        let p: Arc<dyn Probe> = p.clone();
        inventory::scan(
            &models,
            &NO_FOLDERS,
            p,
            states.suite_db(),
            Arc::new(|| false),
        )
    };

    let probe = Arc::new(OpenedProbe::default());
    let first = scan(&probe).await.unwrap().files;
    assert_eq!(
        probe.opened(),
        ["a.safetensors", "b.gguf"],
        "each file opened once, for its header and its hash"
    );
    let families: Vec<Option<&str>> = first.iter().map(|f| f.family.as_deref()).collect();
    assert_eq!(families, [Some("arch-x"), Some("arch-g")]);

    let probe = Arc::new(OpenedProbe::default());
    let second = scan(&probe).await.unwrap().files;
    assert!(probe.opened().is_empty(), "{:?}", probe.opened());
    assert_eq!(second, first);

    // The same file reached through another link keeps its cached hash and family.
    hard_link(
        &models.join(r"checkpoints\a.safetensors"),
        &models.join(r"linked\a_link.safetensors"),
    );
    let probe = Arc::new(OpenedProbe::default());
    let third = scan(&probe).await.unwrap().files;
    assert!(probe.opened().is_empty(), "{:?}", probe.opened());
    let linked = third
        .iter()
        .find(|f| f.path == r"linked\a_link.safetensors")
        .expect("the link");
    assert_eq!(linked.family.as_deref(), Some("arch-x"));
    assert_eq!(linked.sha256, first[0].sha256);

    // A changed file is read again, header and all.
    touch_later(&models.join(r"text\b.gguf"));
    let probe = Arc::new(OpenedProbe::default());
    let fourth = scan(&probe).await.unwrap().files;
    assert_eq!(probe.opened(), ["b.gguf"]);
    let b = fourth.iter().find(|f| f.path == r"text\b.gguf").unwrap();
    assert_eq!(b.family.as_deref(), Some("arch-g"));
}

/// A hard link `link` to `target`, its folder made first.
#[allow(clippy::disallowed_methods)]
fn hard_link(target: &Path, link: &Path) {
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::fs::hard_link(target, link).unwrap();
}

/// Pickles are opened only to hash them (CORE-130), never parsed for a family (CORE-164).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-164, CORE-130
async fn pickle_formats_are_never_parsed() {
    let env = TestEnv::new();
    let states =
        StateRegistry::open(&env.env, Arc::new(|what: &str| panic!("fatal: {what}"))).unwrap();
    let models = env.root().join("comfy").join("models");
    let header = safetensors(&json!({"__metadata__": {"modelspec.architecture": "arch-s"}}));
    for name in ["m.ckpt", "m.pt", "m.pth", "m.bin"] {
        // A pickle that starts like a safetensors header: still never read as one.
        lil_testkit::files::write_file(&models.join(name), &header);
    }
    lil_testkit::files::write_file(&models.join("s.sft"), &header);
    let db = states.suite_db();
    let probe = Arc::new(OpenedProbe::default());
    let p: Arc<dyn Probe> = probe.clone();
    let first = inventory::scan(&models, &NO_FOLDERS, p, db.clone(), Arc::new(|| false))
        .await
        .unwrap()
        .files;
    assert_eq!(
        probe.opened(),
        ["m.bin", "m.ckpt", "m.pt", "m.pth", "s.sft"],
        "each opened once, a pickle only for its hash"
    );
    for f in &first {
        let want = (f.path == "s.sft").then_some("arch-s");
        assert_eq!(f.family.as_deref(), want, "{f:?}");
        assert!(f.sha256.is_some(), "every file is hashed: {f:?}");
    }
    // Every cached family forgotten, as rows from before plan 4a are: only the header formats
    // are opened to read them.
    let conn = rusqlite::Connection::open(db.path()).unwrap();
    conn.execute("UPDATE model_hashes SET family = NULL, family_read = 0", [])
        .unwrap();
    drop(conn);
    let probe = Arc::new(OpenedProbe::default());
    let p: Arc<dyn Probe> = probe.clone();
    let second = inventory::scan(&models, &NO_FOLDERS, p, db, Arc::new(|| false))
        .await
        .unwrap()
        .files;
    assert_eq!(probe.opened(), ["s.sft"], "no pickle file was opened");
    assert_eq!(second, first);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130
async fn captures_keep_the_newest_10() {
    let env = TestEnv::new();
    let states =
        StateRegistry::open(&env.env, Arc::new(|what: &str| panic!("fatal: {what}"))).unwrap();
    let db = states.suite_db();
    let at = |n: i64| json!({"n": n, "comfyui": format!("rev-{n}")});
    for n in 0..12 {
        let kept = environment::store_capture(&db, "comfyui", &at(n), 1_000 + n)
            .await
            .unwrap();
        assert!(kept, "{n}");
    }
    // A clock that gives no later time still orders the next capture after the newest.
    environment::store_capture(&db, "comfyui", &at(12), 5)
        .await
        .unwrap();
    environment::store_capture(&db, "other", &at(0), 1)
        .await
        .unwrap();
    let kept = environment::recent(&db, "comfyui", 20).await.unwrap();
    let ns: Vec<i64> = kept.iter().map(|c| c["n"].as_i64().unwrap()).collect();
    assert_eq!(
        ns,
        [12, 11, 10, 9, 8, 7, 6, 5, 4, 3],
        "the newest 10, newest first"
    );
    assert_eq!(
        environment::recent(&db, "other", 20).await.unwrap().len(),
        1
    );
    assert_eq!(
        environment::recent(&db, "comfyui", 2).await.unwrap().len(),
        2
    );
}

/// A ComfyUI folder at `version` with node packs `nodes` (`(folder, version)`).
fn comfy_tree(root: &Path, version: &str, nodes: &[(&str, &str)]) {
    lil_testkit::files::write_file(
        &root.join("pyproject.toml"),
        format!("[project]\nname = \"comfyui\"\nversion = \"{version}\"\n").as_bytes(),
    );
    for (name, v) in nodes {
        lil_testkit::files::write_file(
            &root.join("custom_nodes").join(name).join("pyproject.toml"),
            format!("[project]\nname = \"{name}\"\nversion = \"{v}\"\n").as_bytes(),
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130
async fn environment_lists_changes_between_two_captures() {
    let env = TestEnv::new();
    let (old_root, new_root) = (env.root().join("old"), env.root().join("new"));
    comfy_tree(
        &old_root,
        "0.42.0",
        &[
            ("pack-a", "1.0.0"),
            ("pack-b", "2.0.0"),
            ("pack-gone", "3.0.0"),
        ],
    );
    comfy_tree(
        &new_root,
        "0.42.1",
        &[
            ("pack-a", "1.1.0"),
            ("pack-b", "2.0.0"),
            ("pack-c", "0.1.0"),
            // ComfyUI-Manager's folder of disabled packs is no node.
            (".disabled", "9.9.9"),
        ],
    );
    let stats = json!({"system": {"comfyui_version": "0.42.1"}});
    let capture = |root: &Path, driver: &str, at: &str| {
        serde_json::to_value(environment::capture(
            stats.clone(),
            Some(driver.into()),
            Some(root),
            at.into(),
        ))
        .unwrap()
    };
    let older = capture(&old_root, "100.1", "2026-10-24T00:00:00Z");
    let newer = capture(&new_root, "100.2", "2026-10-24T01:00:00Z");
    let changes = serde_json::to_value(environment::changes(&newer, &older)).unwrap();
    assert_eq!(
        changes,
        json!([
            {"what": "comfyui", "from": "0.42.0", "to": "0.42.1", "change": "changed"},
            {"what": "node", "name": "pack-a", "from": "1.0.0", "to": "1.1.0", "change": "changed"},
            {"what": "node", "name": "pack-c", "to": "0.1.0", "change": "added"},
            {"what": "node", "name": "pack-gone", "from": "3.0.0", "change": "removed"},
            {"what": "driver", "from": "100.1", "to": "100.2", "change": "changed"},
        ])
    );
    // A driver that isn't known is no change.
    let mut unknown = newer.clone();
    unknown["driver"] = Value::Null;
    assert!(
        environment::changes(&unknown, &older)
            .iter()
            .all(|c| c.what != environment::ChangeWhat::Driver)
    );
    // ComfyUI's and a node's git commit win over their version; a node shows both.
    let git_root = env.root().join("git");
    comfy_tree(&git_root, "0.42.1", &[]);
    env.git_init(&git_root);
    let commit = env
        .git(&git_root, &["rev-parse", "HEAD"])
        .trim()
        .to_string();
    let with_git = capture(&git_root, "100.2", "2026-10-24T02:00:00Z");
    assert_eq!(with_git["comfyui"], commit.as_str());
    let node = env
        .root()
        .join("git-node")
        .join("custom_nodes")
        .join("pack-g");
    lil_testkit::files::write_file(
        &node.join("pyproject.toml"),
        b"[project]\nname = \"pack-g\"\nversion = \"5.0.0\"\n",
    );
    env.git_init(&node);
    let node_commit = env.git(&node, &["rev-parse", "HEAD"]).trim().to_string();
    let with_node = capture(
        &env.root().join("git-node"),
        "100.2",
        "2026-10-24T03:00:00Z",
    );
    let added = environment::changes(&with_node, &json!({"nodes": []}));
    assert_eq!(
        added[0].to.as_deref(),
        Some(format!("5.0.0 ({node_commit})").as_str())
    );
    assert_eq!(
        environment::changes(&newer, &newer),
        Vec::new(),
        "nothing changed"
    );

    // Through the engines: the newest two of the stored captures, newest first.
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    let rig = Rig::new(&env);
    let view = environment::environment(&rig.engines).await.unwrap();
    let view = serde_json::to_value(view).unwrap();
    assert_eq!(view, json!({"captures": [], "changes": []}));
    let db = rig.states.suite_db();
    environment::store_capture(&db, "comfyui", &older, 1)
        .await
        .unwrap();
    environment::store_capture(&db, "comfyui", &newer, 2)
        .await
        .unwrap();
    let view = serde_json::to_value(environment::environment(&rig.engines).await.unwrap()).unwrap();
    assert_eq!(view["captures"], json!([newer, older]));
    assert_eq!(view["changes"], changes);
}

/// QA-110: a custom node updated while the core runs shows in the "what changed" of a finding
/// that first occurs after it, outside any job. A job that ran in between and used a model lists
/// that model in its own record, and no such finding's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-110
async fn a_node_updated_while_the_core_runs_shows_in_what_changed() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    let node = fake.root().join("custom_nodes").join("pack-n");
    let version = |v: &str| {
        lil_testkit::files::write_file(
            &node.join("pyproject.toml"),
            format!("[project]\nname = \"pack-n\"\nversion = \"{v}\"\n").as_bytes(),
        );
    };
    version("1.2.0");
    lil_testkit::files::write_file(&fake.root().join(r"models\checkpoints\x.safetensors"), b"x");
    fake.set_object_info(object_info(json!({})));
    let rig = Rig::new(&env);
    let clock = FakeClock::new();
    let slot = Arc::new(std::sync::OnceLock::new());
    let _ = slot.set(rig.engines.clone());
    let d = Diagnostics::new(
        env.env.clone(),
        clock.clone(),
        rig.events.clone(),
        DiagnosticsSources {
            engines: Some(slot),
            ..DiagnosticsSources::default()
        },
        Store::open(&env.env.local_dir().join(STORE_FILE), clock.clone()),
    );
    rig.jobs.add_completion(d.clone());
    rig.ready().await;
    rig.observed().await;
    for key in ["s1", "s2"] {
        clock.advance(Duration::from_secs(60));
        d.run_opened(CORE_START, key);
        d.run_recorded(CORE_START, key, None).await;
        d.run_closed(CORE_START, key, true);
    }
    let changed = |subject: &str| {
        let place = Place::new(Component::Workspace, subject);
        clock.advance(Duration::from_secs(1));
        d.report(&codes::USAGE_PENDING, place.clone(), "pending", Value::Null);
        let detail = d.finding(&finding_id(codes::USAGE_PENDING.code, &place));
        let shown = serde_json::to_value(detail.unwrap().what_changed).unwrap();
        assert_eq!(shown["against"]["kind"], CORE_START, "{shown}");
        shown["fields"].clone()
    };

    version("1.3.0");
    let scan = inventory::inventory_spec(1);
    let scan = rig.jobs.submit(&rig.caller(), scan).await.unwrap();
    assert_eq!(rig.done(&scan.job_id).await.status, JobStatus::Succeeded);
    let updated = json!([{
        "field": "comfyui.nodes.pack-n", "change": "changed", "was": "1.2.0", "now": "1.3.0",
    }]);
    assert_eq!(changed("0000000000000031"), updated);

    let graph = graph_with(json!({
        "3": {"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": "x.safetensors"}},
    }));
    let id = rig.submit(graph).await;
    rig.done(&id).await;
    d.store().flush();
    let record: String = rusqlite::Connection::open(env.env.local_dir().join(STORE_FILE))
        .unwrap()
        .query_row(
            "SELECT record FROM env_records WHERE hash = (SELECT env_hash FROM runs WHERE key = ?1)",
            [&id],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        record.contains("x.safetensors"),
        "the job used it: {record}"
    );
    assert_eq!(changed("0000000000000032"), updated);
}

#[test] // spec: CORE-130
fn argv_inside_root_is_kept_relative_to_it() {
    let env = TestEnv::new();
    let root = env.root().join("Comfy");
    let inside = |rest: &str| format!("{}\\{rest}", root.display());
    let stats = json!({"system": {"argv": [
        inside("main.py"),
        "--output-directory",
        inside("out").to_uppercase(),
        format!("--temp-directory={}", inside("tmp")),
        root.display().to_string(),
        "D:\\elsewhere\\main.py",
        "--lowvram",
    ]}});
    let captured = environment::capture(stats, None, Some(&root), "t".into());
    assert_eq!(
        captured.system_stats["system"]["argv"],
        json!([
            "main.py",
            "--output-directory",
            "OUT",
            "--temp-directory=tmp",
            ".",
            "D:\\elsewhere\\main.py",
            "--lowvram"
        ])
    );
}

/// Restarts that change nothing store nothing, so the capture a rollback needs stays (plan 4a
/// ruling, 2026-10-24).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130
async fn quiet_restarts_keep_the_rollback_capture() {
    let env = TestEnv::new();
    let states =
        StateRegistry::open(&env.env, Arc::new(|what: &str| panic!("fatal: {what}"))).unwrap();
    let db = states.suite_db();
    let capture = |version: &str, driver: Value, free: i64| {
        json!({"system_stats": {"devices": [{"vram_free": free}]}, "driver": driver,
               "comfyui": "0.42.1", "captured": format!("t{free}"),
               "nodes": [{"name": "pack-a", "git_rev": null, "version": version}]})
    };
    let before = capture("1.0.0", json!("100.1"), 1);
    let after = capture("1.1.0", json!("100.1"), 2);
    assert!(
        environment::store_capture(&db, "comfyui", &before, 1)
            .await
            .unwrap()
    );
    assert!(
        environment::store_capture(&db, "comfyui", &after, 2)
            .await
            .unwrap()
    );
    for n in 0..10 {
        // Free memory, the time and an unknown driver are no change.
        let driver = if n % 2 == 0 {
            Value::Null
        } else {
            json!("100.1")
        };
        let quiet = capture("1.1.0", driver, 10 + n);
        let kept = environment::store_capture(&db, "comfyui", &quiet, 10 + n)
            .await
            .unwrap();
        assert!(!kept, "restart {n} changed nothing");
    }
    let kept = environment::recent(&db, "comfyui", 20).await.unwrap();
    assert_eq!(kept, [after.clone(), before.clone()]);
    let changes = environment::changes(&kept[0], &kept[1]);
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].from.as_deref(), Some("1.0.0"));

    // A capture taken before the first GPU reading has no driver: the first known driver is
    // stored as a new row, so a driver update after it is recorded (plan 4a ruling).
    let engine = "driver-test";
    let at = |driver: Value, free: i64| capture("1.1.0", driver, free);
    let unknown = at(Value::Null, 100);
    let d570 = at(json!("570.10"), 101);
    let d580 = at(json!("580.20"), 104);
    assert!(
        environment::store_capture(&db, engine, &unknown, 1)
            .await
            .unwrap()
    );
    assert!(
        environment::store_capture(&db, engine, &d570, 2)
            .await
            .unwrap(),
        "the driver became known"
    );
    for (n, quiet) in [at(json!("570.10"), 102), at(Value::Null, 103)]
        .iter()
        .enumerate()
    {
        let kept = environment::store_capture(&db, engine, quiet, 3 + i64::try_from(n).unwrap())
            .await
            .unwrap();
        assert!(!kept, "quiet restart {n}");
    }
    assert!(
        environment::store_capture(&db, engine, &d580, 10)
            .await
            .unwrap(),
        "the driver changed"
    );
    let kept = environment::recent(&db, engine, 20).await.unwrap();
    assert_eq!(kept, [d580.clone(), d570.clone(), unknown.clone()]);
    let changes = serde_json::to_value(environment::changes(&kept[0], &kept[1])).unwrap();
    assert_eq!(
        changes,
        json!([{"what": "driver", "from": "570.10", "to": "580.20", "change": "changed"}])
    );
}

/// A probe that can't open any file to read it.
#[derive(Debug, Default)]
struct ClosedProbe;

impl Probe for ClosedProbe {
    fn identity(&self, path: &Path) -> std::io::Result<FileIdentity> {
        SystemProbe.identity(path)
    }

    fn volume_info(&self, path: &Path) -> std::io::Result<VolumeInfo> {
        SystemProbe.volume_info(path)
    }

    fn open_read(&self, _path: &Path) -> std::io::Result<std::fs::File> {
        Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the file is locked",
        ))
    }
}

/// `family_read` of the cached row whose path ends with `name`.
fn family_read(db: &lil_core::state::StateDb, name: &str) -> i64 {
    let conn = rusqlite::Connection::open(db.path()).unwrap();
    conn.query_row(
        "SELECT family_read FROM model_hashes WHERE path LIKE ?1",
        [format!("%\\{name}")],
        |r| r.get(0),
    )
    .unwrap()
}

/// A header that couldn't be read is read again next time (`family_read` stays 0).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-164
async fn a_family_read_that_fails_is_read_again() {
    let env = TestEnv::new();
    let states =
        StateRegistry::open(&env.env, Arc::new(|what: &str| panic!("fatal: {what}"))).unwrap();
    let models = env.root().join("comfy").join("models");
    let st = safetensors(&json!({"__metadata__": {"modelspec.architecture": "arch-x"}}));
    lil_testkit::files::write_file(&models.join("a.safetensors"), &st);
    let db = states.suite_db();
    let scan = |probe: Arc<dyn Probe>| {
        inventory::scan(&models, &NO_FOLDERS, probe, db.clone(), Arc::new(|| false))
    };
    scan(Arc::new(SystemProbe)).await.unwrap();
    let conn = rusqlite::Connection::open(db.path()).unwrap();
    conn.execute("UPDATE model_hashes SET family = NULL, family_read = 0", [])
        .unwrap();
    drop(conn);

    let closed = scan(Arc::new(ClosedProbe)).await.unwrap().files;
    assert_eq!(closed[0].family, None);
    assert!(closed[0].sha256.is_some(), "the cached hash stays");
    assert_eq!(family_read(&db, "a.safetensors"), 0, "to be read again");

    let read = scan(Arc::new(SystemProbe)).await.unwrap().files;
    assert_eq!(read[0].family.as_deref(), Some("arch-x"));
    assert_eq!(family_read(&db, "a.safetensors"), 1);
}

/// A registry that can't be read names no file `orphan` and nothing `missing` (plan 4a
/// ruling, 2026-10-24); the report says why.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-164
async fn models_report_does_not_guess_from_an_unreadable_registry() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    let models = fake.root().join("models");
    let plain = safetensors(&json!({"__metadata__": {}}));
    lil_testkit::files::write_file(&models.join("a.safetensors"), &plain);
    lil_testkit::files::write_file(&models.join("a_copy.safetensors"), &plain);
    let rig = Rig::new(&env);
    rig.ready().await;
    rig.observed().await;
    let report = async || {
        serde_json::to_value(inventory::models_report(&rig.engines).await.unwrap()).unwrap()
    };
    let none = report().await;
    assert_eq!(none["registry"], "no_workspace", "{none}");

    let ws = env.make_workspace("unreadable");
    env.register_workspace(&ws, true);
    let absent = report().await;
    assert_eq!(absent["registry"], "missing", "{absent}");
    lil_testkit::files::write_file(
        &ws.join(r"registry\models.yaml"),
        b"<<<<<<< HEAD\n- id: [unclosed\n",
    );
    let broken = report().await;
    assert_eq!(broken["registry"], "unreadable", "{broken}");
    for r in [&none, &absent, &broken] {
        assert_eq!(r["missing"], json!([]), "{r}");
        for e in r["models"].as_array().unwrap() {
            assert_eq!(states_of(e), ["duplicate", "unknown_family"], "{e}");
            assert!(e.get("model_id").is_none(), "{e}");
        }
    }
}

/// The report lists a file of an extra folder as if it stood below `models`, and says nothing
/// more of it than of any other.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130, CORE-164
async fn models_report_lists_the_extra_model_folders() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    let shared = env.root().join("shared");
    lil_testkit::files::write_file(&fake.root().join(r"models\loras\own.safetensors"), b"own");
    lil_testkit::files::write_file(&shared.join(r"l\extra.safetensors"), b"extra");
    lil_testkit::files::write_file(&fake.root().join("extra_model_paths.yaml"), b"a: {\n");
    let yaml = env.root().join("more.yaml");
    lil_testkit::files::write_file(&yaml, b"a:\n  base_path: shared\n  loras: l\n");
    let yaml = yaml.to_str().unwrap();
    fake.set_argv(&["main.py", "--extra-model-paths-config", yaml]);
    let rig = Rig::new(&env);
    rig.ready().await;
    // The root's own file can't be read: the inventory goes on.
    rig.observed().await;
    let report = inventory::models_report(&rig.engines).await.unwrap();
    let paths: Vec<&str> = report.models.iter().map(|m| m.path.as_str()).collect();
    assert_eq!(
        paths,
        [r"loras\extra.safetensors", r"loras\own.safetensors"]
    );
    let text = serde_json::to_string(&report.models).unwrap();
    assert!(!text.contains("shared"), "{text}");
}

/// Where ComfyUI looks for models is what the running one was started with, else what the core
/// would start it with, else what was last known.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130
async fn model_args_are_the_running_engines_or_the_next_ones() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    let table = |autostart: bool| {
        env.suite_toml_set(&format!(
            "[engines.comfyui]\nport = {}\nroot = '{}'\nautostart = {autostart}\n\
             extra_args = ['--mine']\n",
            fake.port(),
            fake.root().to_str().unwrap()
        ));
    };
    fake.set_argv(&["main.py", "--theirs"]);
    for (autostart, stopped) in [(false, vec!["main.py", "--theirs"]), (true, vec!["--mine"])] {
        table(autostart);
        let rig = Rig::new(&env);
        assert_eq!(rig.engines.model_args(), ["--mine"], "nothing seen yet");
        rig.ready().await;
        assert_eq!(rig.engines.model_args(), ["main.py", "--theirs"]);
        fake.refuse_http(true);
        rig.engines.tick().await;
        assert_eq!(rig.comfy().await.state, EngineState::Stopped);
        assert_eq!(rig.engines.model_args(), stopped);
        fake.refuse_http(false);
        rig.close().await;
    }
}
