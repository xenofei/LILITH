//! One ComfyUI prompt run by a job kind of its own (`run_prompt`, `cancel_prompt`), which keeps
//! what was made before the prompt was stopped (`Keep::WhatWasMade`): a cancel, an error that
//! ends the job, one that is retried first, giving way, a pause; what earlier attempts left in
//! ComfyUI's folder; and the models such a job's environment record names. How long a job waits for
//! ComfyUI to stop is in `comfy_kept/stops.rs`.
//!
//! Each test drives the jobs and the engines in process against the in-process `FakeComfy`, as
//! `comfy_client.rs` does; wall-clock durations are failure deadlines and poll pauses only.
#![allow(
    clippy::result_large_err,
    reason = "JobFailure holds the wire ErrorBody, as in lil-core itself"
)]

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use lil_core::diagnostics::{Diagnostics, DiagnosticsSources, STORE_FILE, Store};
use lil_core::engines::Engines;
use lil_core::engines::comfyui::{
    Keep, PromptArgs, StagedOutput, cancel_prompt, inventory, prompt_spec, run_prompt,
};
use lil_core::events::EventBus;
use lil_core::jobs::{
    JobCaller, JobCtx, JobDone, JobFailure, JobFuture, JobHandler, JobId, JobSpec, JobStatus,
    JobSummary, Jobs, Lane, PauseReason, Priority, SubmittedSlot,
};
use lil_core::state::StateRegistry;
use lil_core::store::FailPoints;
use lil_core::telemetry::{HwSources, PowerSettings, Telemetry, TickMode};
use lil_core::workspace::WorkspaceHub;
use lil_platform::fs::SystemProbe;
use lil_platform::sockets::OsSockets;
use lil_platform::{Clock, IdSource};
use lil_protocol::{CallerKind, ErrorBody, RetryPolicy};
use lil_testkit::{FakeClock, FakeComfy, FakeFailure, SeqIds, TestEnv};
use serde_json::{Value, json};

#[path = "comfy_kept/stops.rs"]
mod stops;

/// How long a test waits for something before it fails (never a pass condition).
const DEADLINE: Duration = Duration::from_secs(30);
/// Pause between polls of a state that changes on its own.
const POLL: Duration = Duration::from_millis(20);
/// The kind these tests register.
const KEPT_KIND: &str = "test.kept";

/// What one attempt of a kept job gave.
#[derive(Debug, Clone)]
struct Ran {
    files: Vec<StagedOutput>,
    stopped: Option<ErrorBody>,
    windows: usize,
}

/// The attempts of the kept jobs, in order; `None` for one that ended without a result.
type Attempts = Arc<Mutex<Vec<Option<Ran>>>>;

/// Runs the prompt of its arguments and keeps what was made. Its arguments are `{graph}`, with
/// `input` too when that node of the graph gets a file of the job's cache folder; or `{models}`
/// with no graph in them: it then makes one of its own.
struct Kept {
    engines: Weak<Engines>,
    attempts: Attempts,
    /// The folder of the jobs' cache folders.
    jobs_cache: PathBuf,
}

impl JobHandler for Kept {
    fn kind(&self) -> &'static str {
        KEPT_KIND
    }

    fn run<'a>(&'a self, job: &'a JobCtx) -> JobFuture<'a, Result<JobDone, JobFailure>> {
        Box::pin(async move {
            let graph = job.spec.args.get("graph").cloned();
            let inputs = job.spec.args.get("input").map(|node| {
                let path = self.jobs_cache.join(job.id.as_str()).join("input.png");
                lil_testkit::files::write_file(&path, b"an input");
                json!({"node": node, "input": "image", "path": path})
            });
            let args: PromptArgs = serde_json::from_value(json!({
                "graph": graph.unwrap_or_else(|| saves(1)),
                "inputs": inputs.into_iter().collect::<Vec<Value>>(),
            }))
            .unwrap();
            let run = run_prompt(&self.engines, job, args, Keep::WhatWasMade).await;
            let seen = run.as_ref().ok().map(|run| Ran {
                files: run.files.clone(),
                stopped: run.stopped.as_ref().map(|failure| match failure {
                    JobFailure::Final(error) => error.clone(),
                    other => panic!("a stop is final: {other:?}"),
                }),
                windows: run.done.windows.len(),
            });
            self.attempts.lock().unwrap().push(seen);
            run.map(|run| run.done)
        })
    }

    fn cancel_in_engine<'a>(&'a self, job: &'a JobCtx) -> JobFuture<'a, ()> {
        Box::pin(cancel_prompt(&self.engines, job))
    }
}

/// The jobs and the engines of one in-process "core", attached to a fake, with the kept kind.
struct Rig {
    jobs: Arc<Jobs>,
    engines: Arc<Engines>,
    events: Arc<EventBus>,
    clock: Arc<FakeClock>,
    failpoints: Arc<FailPoints>,
    attempts: Attempts,
    _telemetry: Arc<Telemetry>,
}

impl Rig {
    fn new(env: &TestEnv, fake: &FakeComfy) -> Rig {
        env.suite_toml_set(&format!(
            "[engines.comfyui]\nport = {}\nroot = '{}'\nautostart = false\n",
            fake.port(),
            fake.root().to_str().unwrap()
        ));
        let states = Arc::new(
            StateRegistry::open(&env.env, Arc::new(|what: &str| panic!("fatal: {what}"))).unwrap(),
        );
        let clock = FakeClock::new();
        let dyn_clock: Arc<dyn Clock> = clock.clone();
        let events = Arc::new(EventBus::new(dyn_clock.clone()));
        let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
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
            states,
            hub,
            events.clone(),
            dyn_clock.clone(),
            ids,
            failpoints.clone(),
        );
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
        let attempts = Attempts::default();
        jobs.register(Arc::new(Kept {
            engines: Arc::downgrade(&engines),
            attempts: attempts.clone(),
            jobs_cache: env.env.local_dir().join("cache").join("jobs"),
        }));
        Rig {
            jobs,
            engines,
            events,
            clock,
            failpoints,
            attempts,
            _telemetry: telemetry,
        }
    }

    fn caller(&self) -> JobCaller {
        JobCaller {
            idem_scope: "cli|none".into(),
            caller: CallerKind::Cli,
            workspace: None,
            trace_id: "t_kept".into(),
            idem_key: None,
            call_id: "c_0000000000000001".into(),
            reservation: None,
            submitted: Arc::new(SubmittedSlot::new()),
            origin: None,
            retry_of: None,
        }
    }

    async fn submit(&self, spec: JobSpec) -> String {
        self.jobs.submit(&self.caller(), spec).await.unwrap().job_id
    }

    /// Submits an agent's job of the kept kind with `args`.
    async fn submit_kept(&self, args: Value) -> String {
        let mut spec = prompt_spec(args, Priority::Agent, "test", None, 60);
        spec.kind = KEPT_KIND;
        self.submit(spec).await
    }

    async fn cancel(&self, id: &str) {
        self.jobs
            .cancel(&self.caller(), &JobId(id.into()))
            .await
            .unwrap();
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

    /// Waits until the job's substatus is `want`.
    async fn until(&self, id: &str, want: &str) {
        let deadline = Instant::now() + DEADLINE;
        loop {
            let id = JobId(id.into());
            let job = self.jobs.get(&self.caller(), &id).await.unwrap();
            if job.substatus.as_deref() == Some(want) {
                return;
            }
            assert!(Instant::now() < deadline, "not {want}: {job:?}");
            tokio::time::sleep(POLL).await;
        }
    }

    /// Whether each attempt so far gave a result.
    fn attempts(&self) -> Vec<bool> {
        let attempts = self.attempts.lock().unwrap();
        attempts.iter().map(Option::is_some).collect()
    }

    /// What the last attempt gave.
    fn kept(&self) -> Ran {
        let attempts = self.attempts.lock().unwrap();
        attempts.last().unwrap().clone().expect("a result")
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

/// A graph of `n` branches, each with a size of its own: images `11`, `12`, … saved by `21`,
/// `22`, ….
fn saves(n: u32) -> Value {
    let mut graph = serde_json::Map::new();
    for i in 1..=n {
        let image = json!({"class_type": "EmptyImage",
                           "inputs": {"width": 64 * i, "height": 64, "batch_size": 1,
                                      "color": 0}});
        let save = json!({"class_type": "SaveImage",
                          "inputs": {"images": [format!("1{i}"), 0],
                                     "filename_prefix": "ComfyUI"}});
        graph.insert(format!("1{i}"), image);
        graph.insert(format!("2{i}"), save);
    }
    Value::Object(graph)
}

/// The names in the fake's output folder, sorted.
fn output(fake: &FakeComfy) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(fake.output_dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Waits until the fake's output folder satisfies `pred`.
async fn until_output(fake: &FakeComfy, what: &str, pred: impl Fn(&[String]) -> bool) {
    let deadline = Instant::now() + DEADLINE;
    while !pred(&output(fake)) {
        assert!(
            Instant::now() < deadline,
            "{what}: not within {DEADLINE:?}: {:?}",
            output(fake)
        );
        tokio::time::sleep(POLL).await;
    }
}

fn count(fake: &FakeComfy, method: &str, path: &str) -> usize {
    fake.requests()
        .iter()
        .filter(|r| r.method == method && r.path.trim_start_matches("/api") == path)
        .count()
}

/// The ids of the prompts posted so far.
fn prompts(fake: &FakeComfy) -> Vec<String> {
    fake.requests()
        .into_iter()
        .filter(|r| r.method == "POST" && r.path.trim_start_matches("/api") == "/prompt")
        .map(|r| r.body.unwrap()["prompt_id"].as_str().unwrap().to_string())
        .collect()
}

/// The nodes of `files`, sorted; each file is there and is the picture its node makes.
fn nodes(fake: &FakeComfy, files: &[StagedOutput]) -> Vec<String> {
    let mut nodes = Vec::new();
    for file in files {
        let bytes = std::fs::read(&file.path).unwrap();
        assert_eq!(file.sha256, lil_testkit::files::sha256_bytes(&bytes));
        if file.node.starts_with('2') {
            let made = fake.picture(&saves(3), &file.node);
            assert_eq!(bytes, made, "the picture of node {}", file.node);
        }
        nodes.push(file.node.clone());
    }
    nodes.sort();
    nodes
}

/// Cancelled after the first of three: the job is done with that picture, known by its node (the
/// second branch ran first here), and says it was cancelled.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancel_after_the_first_output_keeps_it() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    let rig = Rig::new(&env, &fake);
    fake.run_branches_in(&["22"]);
    fake.hold_next_after(1);
    let id = rig.submit_kept(json!({"graph": saves(3)})).await;
    until_output(&fake, "one output", |names| names.len() == 1).await;
    rig.cancel(&id).await;
    let job = rig.done(&id).await;
    assert_eq!(job.status, JobStatus::Succeeded, "{job:?}");
    let Ran { files, stopped, .. } = rig.kept();
    assert_eq!(nodes(&fake, &files), ["22"]);
    let stopped = stopped.expect("it says why it stopped");
    assert_eq!(stopped.code, "job.cancelled");
    assert_eq!(output(&fake), [""; 0], "ComfyUI's copy is taken");
    let result = job.result.unwrap();
    let paths: Vec<PathBuf> = files.iter().map(|f| f.path.clone()).collect();
    let listed: Vec<PathBuf> = result.artifacts.iter().map(|a| (&a.path).into()).collect();
    assert_eq!(listed, paths, "the files are the job's artifacts, in order");
    let prompt = &prompts(&fake)[0];
    assert_eq!(count(&fake, "POST", &format!("/jobs/{prompt}/cancel")), 1);
    assert_eq!(count(&fake, "POST", "/interrupt"), 0);
}

/// A cancel that comes when the last picture is made finds a prompt that worked: its result has
/// every picture and no stop, and its window counts as one that worked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancel_after_the_last_output_leaves_a_prompt_that_worked() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    let rig = Rig::new(&env, &fake);
    fake.hold_next_after(2);
    // Written together with the prompt's end: the sign that it worked before the cancel.
    fake.report_extra_output("last.png", true);
    let id = rig.submit_kept(json!({"graph": saves(2)})).await;
    until_output(&fake, "two outputs", |names| names.len() == 2).await;
    let prompt = prompts(&fake).remove(0);
    fake.hang_http(true);
    // The cancel is on its way (it answers once ComfyUI does) while the prompt ends.
    let ends = async {
        let cancel = format!("/jobs/{prompt}/cancel");
        let deadline = Instant::now() + DEADLINE;
        while count(&fake, "POST", &cancel) == 0 {
            assert!(Instant::now() < deadline, "no cancel was sent");
            tokio::time::sleep(POLL).await;
        }
        fake.release(&prompt);
        until_output(&fake, "the end", |names| names.contains(&"last.png".into())).await;
        fake.hang_http(false);
    };
    tokio::join!(rig.cancel(&id), ends);
    let job = rig.done(&id).await;
    assert_eq!(job.status, JobStatus::Succeeded, "{job:?}");
    let Ran {
        files,
        stopped,
        windows,
    } = rig.kept();
    assert_eq!(nodes(&fake, &files), ["21", "22", "extra0"]);
    assert_eq!((stopped, windows), (None, 1));
}

/// A cancel that is on its way when ComfyUI starts the prompt: the job, already told to end, hears
/// of the start only now, and the time the prompt took counts all the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-065
async fn a_prompt_that_starts_during_its_cancel_has_its_window() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    let outside = fake.add_outside_prompt(true, None);
    let rig = Rig::new(&env, &fake);
    let id = rig.submit_kept(json!({"graph": saves(2)})).await;
    rig.until(&id, "queued_in_engine").await;
    let prompt = prompts(&fake).remove(0);
    fake.hang_http(true);
    let starts = async {
        let cancel = format!("/jobs/{prompt}/cancel");
        let deadline = Instant::now() + DEADLINE;
        while count(&fake, "POST", &cancel) == 0 {
            assert!(Instant::now() < deadline, "no cancel was sent");
            tokio::time::sleep(POLL).await;
        }
        fake.release(&outside);
        until_output(&fake, "two outputs", |names| names.len() == 2).await;
        fake.hang_http(false);
    };
    tokio::join!(rig.cancel(&id), starts);
    let job = rig.done(&id).await;
    assert_eq!(job.status, JobStatus::Succeeded, "{job:?}");
    let Ran { files, windows, .. } = rig.kept();
    assert_eq!(nodes(&fake, &files), ["21", "22"]);
    assert_eq!(windows, 1);
}

/// Cancelled while it waits behind another prompt: ComfyUI has no history of it, and the job ends
/// as cancelled without waiting for one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_prompt_cancelled_before_it_ran_ends_as_cancelled_at_once() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    fake.add_outside_prompt(true, None);
    let rig = Rig::new(&env, &fake);
    let id = rig.submit_kept(json!({"graph": saves(2)})).await;
    rig.until(&id, "queued_in_engine").await;
    rig.cancel(&id).await;
    let job = rig.done(&id).await;
    assert_eq!(job.status, JobStatus::Cancelled, "{job:?}");
    assert_eq!(rig.attempts(), [false]);
    // Waiting for one asks ten times a second for five seconds.
    let asked = count(&fake, "GET", &format!("/history/{}", prompts(&fake)[0]));
    assert!(asked < 10, "asked {asked} times for a history");
}

/// An error of ComfyUI's that isn't retried keeps the picture made before it; so does a cancel
/// from outside the suite. Neither offers a retry of a job that is done. With no picture, the job
/// fails as every job does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_final_error_keeps_what_was_made_before_it() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    let rig = Rig::new(&env, &fake);
    let failure = || FakeFailure::Execution {
        message: "a sample failure".into(),
    };
    fake.fail_next_after(1, failure());
    let id = rig.submit_kept(json!({"graph": saves(3)})).await;
    let job = rig.done(&id).await;
    assert_eq!(job.status, JobStatus::Succeeded, "{job:?}");
    let Ran {
        files,
        stopped,
        windows,
    } = rig.kept();
    assert_eq!(nodes(&fake, &files), ["21"]);
    let stopped = stopped.unwrap();
    assert_eq!(stopped.code, "comfyui.execution_failed");
    assert_eq!(stopped.fix, None);
    let detail = stopped.detail.unwrap();
    assert!(detail.untrusted && detail.text.contains("a sample failure"));
    assert_eq!(windows, 0, "its window isn't one of a prompt that worked");

    fake.hold_next_after(1);
    let id = rig.submit_kept(json!({"graph": saves(3)})).await;
    until_output(&fake, "one output", |names| names.len() == 1).await;
    let client = lil_core::engines::comfyui::ComfyClient::new(&fake.url()).unwrap();
    client.cancel(&prompts(&fake)[1]).await.unwrap();
    assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
    let Ran { files, stopped, .. } = rig.kept();
    assert_eq!(nodes(&fake, &files), ["21"]);
    assert!(stopped.unwrap().message.contains("outside the suite"));

    fake.fail_next(failure());
    let id = rig.submit_kept(json!({"graph": saves(3)})).await;
    let job = rig.done(&id).await;
    assert_eq!(job.status, JobStatus::Failed, "{job:?}");
    assert_eq!(job.error.unwrap().code, "comfyui.execution_failed");
    assert_eq!(prompts(&fake).len(), 3, "each was sent once");
}

/// Out of memory after the first picture on every attempt: it is retried as today, the last
/// attempt's picture is kept, and what the earlier ones left in ComfyUI's folder is removed, with
/// nothing of another job's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn out_of_memory_keeps_the_last_attempts_outputs_only() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    let rig = Rig::new(&env, &fake);
    for _ in 0..3 {
        fake.fail_next_after(1, FakeFailure::Oom);
    }
    let id = rig.submit_kept(json!({"graph": saves(3)})).await;
    let prefix = format!("lil_{}_", id.strip_prefix("j_").unwrap());
    let other = format!("{prefix}5__00001_.png");
    lil_testkit::files::write_file(&fake.output_dir().join(&other), b"another job's");
    let job = rig.done(&id).await;
    assert_eq!(job.status, JobStatus::Succeeded, "{job:?}");
    assert_eq!(rig.attempts(), [false, false, true]);
    let Ran { files, stopped, .. } = rig.kept();
    assert_eq!(nodes(&fake, &files), ["21"]);
    let name = files[0].path.file_name().unwrap().to_string_lossy();
    assert_eq!(name, format!("{prefix}_00003_.png"), "the third attempt's");
    let stopped = stopped.unwrap();
    assert_eq!(stopped.code, "comfyui.out_of_memory");
    assert_eq!(stopped.fix, None, "no retry of a job that is done");
    assert_ne!(stopped.retry, RetryPolicy::Auto);
    assert_eq!(output(&fake), [other]);
}

/// A job that gives way after its first picture keeps nothing and runs again from its first
/// picture. ComfyUI serves that one from its cache and names the old file, so it is still there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn giving_way_keeps_nothing_and_runs_again_whole() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    let rig = Rig::new(&env, &fake);
    rig.jobs.set_preempt_agent_batches(true);
    fake.hold_next_after(1);
    let id = rig.submit_kept(json!({"graph": saves(3)})).await;
    until_output(&fake, "one output", |names| names.len() == 1).await;
    fake.cached_nodes(&["11", "21"]);
    let first = json!({"graph": {
        "1": {"class_type": "EmptyImage",
              "inputs": {"width": 32, "height": 32, "batch_size": 1, "color": 0}},
        "2": {"class_type": "SaveImage",
              "inputs": {"images": ["1", 0], "filename_prefix": "ComfyUI"}},
    }});
    let interactive = rig
        .submit(prompt_spec(first, Priority::Interactive, "test", None, 60))
        .await;
    assert_eq!(rig.done(&interactive).await.status, JobStatus::Succeeded);
    let job = rig.done(&id).await;
    assert_eq!(job.status, JobStatus::Succeeded, "{job:?}");
    assert_eq!(rig.attempts(), [false, true]);
    let Ran { files, stopped, .. } = rig.kept();
    assert_eq!(nodes(&fake, &files), ["21", "22", "23"]);
    assert_eq!(stopped, None);
    assert_eq!(output(&fake), [""; 0]);
}

/// Paused while its prompt waits behind another: it is withdrawn, not cancelled, and runs whole
/// once the lane goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pause_while_it_waits_keeps_nothing_and_runs_whole_later() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    let outside = fake.add_outside_prompt(true, None);
    let rig = Rig::new(&env, &fake);
    let id = rig.submit_kept(json!({"graph": saves(2)})).await;
    rig.until(&id, "queued_in_engine").await;
    rig.jobs.pause(Lane::GpuHeavy, PauseReason::Manual).await;
    rig.until(&id, "queue_paused").await;
    let deadline = Instant::now() + DEADLINE;
    while rig.attempts().is_empty() {
        assert!(Instant::now() < deadline, "the attempt never ended");
        tokio::time::sleep(POLL).await;
    }
    assert_eq!(rig.attempts(), [false]);
    fake.release(&outside);
    rig.jobs.resume(Lane::GpuHeavy, PauseReason::Manual).await;
    assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
    let Ran { files, stopped, .. } = rig.kept();
    assert_eq!(nodes(&fake, &files), ["21", "22"]);
    assert_eq!(stopped, None);
}

/// A picture that can't be staged ends the job with the store's error, as it does for a prompt
/// that worked: it isn't read a second time, and ComfyUI's copy stays. A full disk has a code of
/// its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-128
async fn an_output_that_cant_be_staged_fails_the_job_once() {
    // ERROR_DISK_FULL.
    for (os_error, code) in [(None, "store.io"), (Some(112), "store.disk_full")] {
        let env = TestEnv::new();
        let fake = FakeComfy::start();
        let rig = Rig::new(&env, &fake);
        rig.failpoints.on(
            "jobs.after_outputs",
            Box::new(move || {
                Err(os_error.map_or_else(
                    || std::io::Error::other("a fail point"),
                    std::io::Error::from_raw_os_error,
                ))
            }),
        );
        let message = "a sample failure".into();
        fake.fail_next_after(1, FakeFailure::Execution { message });
        let id = rig.submit_kept(json!({"graph": saves(2)})).await;
        let job = rig.done(&id).await;
        assert_eq!(job.status, JobStatus::Failed, "{job:?}");
        assert_eq!(job.error.unwrap().code, code);
        assert_eq!(output(&fake).len(), 1, "ComfyUI's copy is kept");
        assert_eq!(count(&fake, "GET", "/view"), 1);
    }
}

/// The environment record of any job that runs a prompt names its models: from the graph in its
/// arguments, or from the list its tool filled in when there is no graph yet.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-110
async fn the_environment_record_names_the_models_of_every_kind() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    lil_testkit::files::write_file(&fake.root().join(r"models\checkpoints\x.safetensors"), b"x");
    fake.set_object_info(json!({
        "EmptyImage": {"api_node": false},
        "SaveImage": {"api_node": false},
        "CheckpointLoaderSimple": {"api_node": false},
    }));
    let rig = Rig::new(&env, &fake);
    let engines = Arc::new(OnceLock::new());
    let _ = engines.set(rig.engines.clone());
    let file = env.env.local_dir().join(STORE_FILE);
    let d = Diagnostics::new(
        env.env.clone(),
        rig.clock.clone(),
        rig.events.clone(),
        DiagnosticsSources {
            engines: Some(engines),
            ..DiagnosticsSources::default()
        },
        Store::open(&file, rig.clock.clone()),
    );
    rig.jobs.add_completion(d.clone());
    // The hashes are the inventory's.
    let scan = rig.submit(inventory::inventory_spec(1)).await;
    assert_eq!(rig.done(&scan).await.status, JobStatus::Succeeded);

    let mut graph = saves(1);
    graph["3"] = json!({"class_type": "CheckpointLoaderSimple",
                        "inputs": {"ckpt_name": "x.safetensors"}});
    let models = json!([{"id": "x.safetensors",
                         "sha256": lil_testkit::files::sha256_bytes(b"x")}]);
    for (args, want) in [
        (json!({"graph": graph}), &models),
        (
            json!({"models": ["x.safetensors", "none.safetensors"]}),
            &models,
        ),
        (json!({"note": "x.safetensors"}), &json!([])),
    ] {
        let id = rig.submit_kept(args.clone()).await;
        assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded, "{args}");
        d.store().flush();
        let record: String = rusqlite::Connection::open(&file)
            .unwrap()
            .query_row(
                "SELECT record FROM env_records WHERE hash = \
                 (SELECT env_hash FROM runs WHERE key = ?1)",
                [&id],
                |r| r.get(0),
            )
            .unwrap();
        let record: Value = serde_json::from_str(&record).unwrap();
        assert_eq!(&record["models"], want, "{args}");
    }
}
