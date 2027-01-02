//! The test-channel tools (spec Appendix D): registered only when the channel is `test-*`,
//! module `"test"`. Spec and E2E tests depend on them.
//!
//! | Tool | Effect | Arguments | Result (`structured`) |
//! |---|---|---|---|
//! | `test.echo` | read | `{text}` | `{text}` |
//! | `test.write` | write | `{label, fail?, pad?}` | `{label, executions}`; `fail: true` → `params.invalid`; `pad: n` adds `padding`, n bytes long |
//! | `test.block` | write | `{gate}` | `{gate, executions}` once a test opens the gate |
//! | `test.panic` | read | `{message?}` | panics, with `message` when given |
//! | `test.state_panic` | read | `{}` | panics the suite state actor (QA-012) |
//! | `test.destructive` | destructive | `{cost?}` (a decimal string) | `{count}`: its runs in this core |
//! | `test.ask_everyone` | destructive | `{project?, asset_id}` | `{count}`: its runs in this core; `ConfirmPolicy::EveryCaller` (it asks every caller, Task 10 of plan 4b), its touch `projects/{project}/assets/{asset_id}/` (`delete`), and its facts what `TestGates::set_facts` last set |
//! | `test.emit` | read | `{topic, data}` | `{topic, seq}`: `data` published on `test:<topic>` |
//! | `test.store_write` | write | `{path, text, expect: "new"\|"generated"\|"<sha256>"}` | `{sha256}`, through `Store::write` |
//! | `test.ingest_run` | write | `{project?, asset_id, files: [{name, text}], job_line: bool}` | `{run_id, staging_dir, files: [path]}` |
//! | `test.trash` | write | `{path}` | `{entry_id}`, through `Store::trash` |
//! | `test.watch_fence` | read | `{name}` | `{}` once the workspace's first reconcile has finished and the watcher has handled `<ws>\.lilith\fence\<name>` |
//! | `test.settings` | read | `{project?, settings?}` | the call's resolved `Settings`, `{values, sources}` |
//! | `test.job` | write | `{lane, priority?, gated?, fail?: "transient_2" \| "final" \| "disk_full" \| "stopped", vram_need_mib?, expected_secs?, engine?: "comfyui", external_side_effects?, phases?, silent_secs?, batch?, estimate_key?, fail_message?, asset?: {project, asset_id}}` | `{job}`: a job of kind `test.job`; with `batch: n`, `{jobs}`: `n` of them sharing one `batch_id` |
//! | `test.job_release` | write | `{job_id}` | `{}`: a gated `test.job` goes on |
//! | `test.hw_tick` | write | `{samples}` (1-3600) | the `Snapshot` after `samples` samples of the fake hardware (`LIL_TEST_FAKE_HW`); the core samples only when called |
//! | `test.desktop` | write | `{fullscreen?: "no" \| "d3d" \| "busy" \| "presentation", foreground?: "suite" \| "other", shortcut?: bool, handlers?: bool, toasts?: "ready" \| "not_yet_shown" \| "disabled_for_app" \| "disabled_for_user" \| "disabled_by_policy" \| "elevated" \| "no_platform", post_fails?: bool, clear?: bool}` | `{toasts: [{op: "post" \| "remove", tag, group, title?, body?, launch?, silent?, xml?}], power_held, polls}`: sets the test channel's `FakeDesktop` and reads what it recorded (plan 4a's test contract); the server registers it |
//!
//! `test.job` submits a job that [`TestJobHandler`] runs (the core registers it on test
//! channels): a gated one waits until `test.job_release` (or a cancel), `transient_2` fails
//! its first two attempts with a retryable `store.io`, `final` fails once with
//! `params.invalid`, `disk_full` once with `store.disk_full`; `stopped` ends it as done with a
//! part of its work, stopped by a `store.io`, or by its cancel when it is gated. Its priority is
//! the argument, else the caller's class (CORE-124). A job with `engine` passes through `submitting` and the
//! fail points `jobs.after_post` and `jobs.after_outputs`, as an engine job would;
//! `external_side_effects` marks it as hosted or paid work would be (CORE-128). Plan 4a's
//! test contract (Global Constraints, "Test-channel tools"): `phases` are set in order once it
//! executes (`JobCtx::set_phase`), `silent_secs` keeps it executing that long with no progress
//! (the stall rule's test, ARCH-072), and `batch: n` (1–500) submits `n` such jobs as one
//! batch (P4a-R13), each of which `job.retry` runs again alone. Its estimate key is its
//! `estimate_key` argument, default `"test"` (Appendix G), for the tool and the handler alike.
//! With `asset` (plan 4b's test contract) the job's stored arguments, project and asset id name
//! that asset, so while it is unfinished `asset.trash` of it is `asset.in_use`.
//!
//! `test.comfy_submit` (a `comfy.prompt` job) lives with the engines (`engines::tools`), which
//! the server registers on test channels.
//!
//! `test.settings`'s `settings` argument (dotted keys, or nested mappings) is plan 2b's only
//! source of the settings cascade's request layer (CORE-057 clarification): the dispatcher's
//! settings stage reads it because the tool's input schema declares it, and a key the cascade
//! refuses is `params.invalid`.
//!
//! `test.store_write`, `test.ingest_run` and `test.trash` work in the session's workspace
//! (`workspace.required` without one). `test.ingest_run` does what an engine and the core do
//! for a candidate run: it writes the files into a staging handle with `fsops::write_temp`,
//! takes a run id from `Store::next_run_id`, and commits one candidate run in the ARCH-075
//! order (a new manifest if there is none, status by `change_status(…, CandidateRun)`, each run
//! file with its `sha256`, and a jobs log line when `job_line` is true). An omitted `project`
//! is the call's resolved project (`CallCtx::project`: the session's active project, else the
//! workspace's hint, else its default project).
//!
//! `test.watch_fence` is the watcher fence (Global Constraints, Tests): `RawPipe::fence` writes
//! `<ws>\.lilith\fence\<name>` (`<name>` is `<pid>-<n>`), then calls it, and it returns
//! once the workspace's index is ready and the watcher has handled that file and everything
//! before it. It also returns while git is busy (paths deferred for git count as handled), and
//! at once where the workspace has no folder watch.
//!
//! `pad` exists for the line-cap tests (ARCH-025): a result too large to send.
//!
//! `executions` counts the runs of that tool with that label or gate in this core, failed runs
//! included; `count` counts `test.destructive`'s runs in this core. Its `cost` is read by the
//! estimate stage (`ToolEstimates`), so the call is reserved against the caps. `test.emit` is
//! `read`: it changes no state, only publishes an event (so it needs no idempotency key); a
//! topic that makes no valid name is `params.invalid`.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::UNIX_EPOCH;

use lil_protocol::app::{ConfirmFacts, TouchAccess};
use lil_protocol::{EffectClass, ErrorBody, codes, is_valid_topic};
use lil_schema::{Manifest, StatusEvent, change_status, is_asset_id, is_slug, sha256_hex};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;

use super::registry::{
    CallCtx, ConfirmPolicy, Registry, ToolMeta, TouchDecl, facts_fn, typed_tool, waiting,
    with_estimate_key,
};
use crate::jobs::{
    EngineKind, EstimateKey, JobCtx, JobDone, JobFailure, JobFuture, JobHandler, JobSpec,
    JobSummary, Lane, Priority, Substatus, runner::cancelled_error,
};
use crate::state::StateRegistry;
use crate::store::{CommitOp, Expect, ManifestEdit, OutputMove, StoreError, Writer, WsPath, fsops};
use crate::telemetry::Telemetry;

/// The module every test tool declares.
pub const TEST_MODULE: &str = "test";

/// The gates `test.block` waits on (a gate, once opened, stays open), and the facts
/// `test.ask_everyone`'s facts function answers.
#[derive(Debug)]
pub struct TestGates {
    open: watch::Sender<HashSet<String>>,
    facts: Mutex<Result<Option<ConfirmFacts>, String>>,
}

impl Default for TestGates {
    fn default() -> Self {
        TestGates {
            open: watch::Sender::new(HashSet::new()),
            facts: Mutex::new(Ok(None)),
        }
    }
}

impl TestGates {
    pub fn new() -> TestGates {
        TestGates::default()
    }

    /// What `test.ask_everyone`'s facts function answers from now on: the facts (`None`: it has
    /// none), or `Err(message)` to fail with `state.unavailable` and that message. At first
    /// `Ok(None)`.
    pub fn set_facts(&self, facts: Result<Option<ConfirmFacts>, String>) {
        *self.facts.lock().unwrap_or_else(PoisonError::into_inner) = facts;
    }

    fn facts(&self) -> Result<Option<ConfirmFacts>, String> {
        self.facts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Opens `gate`: every `test.block` waiting on it, and every later one, goes on.
    pub fn open(&self, gate: &str) {
        self.open.send_modify(|open| {
            open.insert(gate.to_string());
        });
    }

    /// Waits until `gate` is open.
    async fn wait(&self, gate: &str) {
        let mut rx = self.open.subscribe();
        // The sender lives as long as `self`, so this cannot fail while we borrow it.
        let _ = rx.wait_for(|open| open.contains(gate)).await;
    }
}

/// The kind of the jobs `test.job` submits.
pub const TEST_JOB_KIND: &str = "test.job";

/// The gate a gated `test.job` waits on.
fn job_gate(job_id: &str) -> String {
    format!("job:{job_id}")
}

/// Runs `test.job`'s jobs (module docs). Its engine cancel does nothing: the job has no
/// engine work.
#[derive(Debug)]
pub struct TestJobHandler {
    gates: Arc<TestGates>,
}

impl TestJobHandler {
    pub fn new(gates: Arc<TestGates>) -> TestJobHandler {
        TestJobHandler { gates }
    }

    async fn attempt(&self, job: &JobCtx) -> Result<JobDone, JobFailure> {
        let args: TestJobArgs = serde_json::from_value(job.spec.args.clone()).map_err(|e| {
            JobFailure::Final(ErrorBody::new(
                &codes::PARAMS_INVALID,
                format!("test.job arguments: {e}"),
                job.trace_id.clone(),
            ))
        })?;
        let io = |e: std::io::Error| {
            JobFailure::Final(ErrorBody::new(
                &codes::STORE_IO,
                format!("a fail point stopped the job: {e}"),
                job.trace_id.clone(),
            ))
        };
        let done = |stopped: Option<ErrorBody>| JobDone {
            structured: json!({"attempt": job.attempt}),
            artifacts: Vec::new(),
            record: None,
            windows: Vec::new(),
            stopped: stopped.map(Box::new),
            folders: Vec::new(),
        };
        if args.engine.is_some() {
            job.failpoint("jobs.after_post").map_err(io)?;
            job.set_substatus(Substatus::Executing).await;
        }
        for phase in &args.phases {
            job.set_phase(phase);
        }
        if args.silent_secs > 0 {
            let mut cancel = job.cancel.clone();
            tokio::select! {
                () = tokio::time::sleep(std::time::Duration::from_secs(args.silent_secs)) => {}
                _ = cancel.wait_for(|c| *c) => {
                    return Err(JobFailure::Final(cancelled_error(&job.trace_id)));
                }
            }
        }
        if args.gated {
            let mut cancel = job.cancel.clone();
            let gate = job_gate(job.id.as_str());
            tokio::select! {
                () = self.gates.wait(&gate) => {}
                _ = cancel.wait_for(|c| *c) => {
                    let error = cancelled_error(&job.trace_id);
                    return match args.fail {
                        Some(TestJobFail::Stopped) => Ok(done(Some(error))),
                        _ => Err(JobFailure::Final(error)),
                    };
                }
            }
        }
        let fail = |spec: &lil_protocol::CodeSpec, message: &str| {
            ErrorBody::new(spec, message, job.trace_id.clone())
        };
        match args.fail {
            Some(TestJobFail::Transient2) if job.attempt <= 2 => {
                return Err(JobFailure::Retryable(fail(
                    &codes::STORE_IO,
                    "test.job failed transiently on purpose",
                )));
            }
            Some(TestJobFail::Final) => {
                return Err(JobFailure::Final(fail(
                    &codes::PARAMS_INVALID,
                    args.fail_message
                        .as_deref()
                        .unwrap_or("test.job was asked to fail"),
                )));
            }
            Some(TestJobFail::DiskFull) => {
                return Err(JobFailure::Final(fail(
                    &codes::STORE_DISK_FULL,
                    "test.job was asked to fail as if the disk were full",
                )));
            }
            Some(TestJobFail::Stopped) => {
                return Ok(done(Some(fail(
                    &codes::STORE_IO,
                    "test.job was asked to stop early",
                ))));
            }
            _ => {}
        }
        if args.engine.is_some() {
            job.failpoint("jobs.after_outputs").map_err(io)?;
        }
        Ok(done(None))
    }
}

impl JobHandler for TestJobHandler {
    fn kind(&self) -> &'static str {
        TEST_JOB_KIND
    }

    fn estimate_key(&self, args: &Value) -> Option<String> {
        Some(test_job_key(args))
    }

    fn run<'a>(&'a self, job: &'a JobCtx) -> JobFuture<'a, Result<JobDone, JobFailure>> {
        Box::pin(self.attempt(job))
    }

    fn cancel_in_engine<'a>(&'a self, _job: &'a JobCtx) -> JobFuture<'a, ()> {
        Box::pin(std::future::ready(()))
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum TestJobFail {
    #[serde(rename = "transient_2")]
    Transient2,
    Final,
    DiskFull,
    /// Done with a part of its work, stopped by an error or, when it is `gated`, by its cancel.
    Stopped,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TestJobArgs {
    lane: Lane,
    #[serde(default)]
    priority: Option<Priority>,
    /// Runs until `test.job_release`.
    #[serde(default)]
    gated: bool,
    #[serde(default)]
    fail: Option<TestJobFail>,
    #[serde(default)]
    vram_need_mib: Option<u64>,
    #[serde(default)]
    expected_secs: Option<u32>,
    #[serde(default)]
    engine: Option<EngineKind>,
    #[serde(default)]
    external_side_effects: bool,
    /// Set in order once the job executes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    phases: Vec<String>,
    /// Executes this long with no progress before it goes on.
    #[serde(default, skip_serializing_if = "is_zero")]
    silent_secs: u64,
    /// 1–500: that many jobs, one batch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 500))]
    batch: Option<u32>,
    /// The estimate key of its jobs (default `"test"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    estimate_key: Option<String>,
    /// The message of a `final` failure (default "test.job was asked to fail").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fail_message: Option<String>,
    /// The asset the job's stored arguments name (plan 4b, Task 11): while it is unfinished,
    /// `asset.trash` of that asset is refused with `asset.in_use`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    asset: Option<TestJobAsset>,
}

/// `test.job`'s `asset`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TestJobAsset {
    project: String,
    asset_id: String,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// The estimate key `test.job` calls get without an `estimate_key` (Appendix G).
const DEFAULT_TEST_KEY: &str = "test";

/// A `test.job` call's (or job's) estimate key: its `estimate_key` argument, else `"test"`.
fn test_job_key(args: &Value) -> String {
    args.get("estimate_key")
        .and_then(Value::as_str)
        .unwrap_or(DEFAULT_TEST_KEY)
        .to_string()
}

/// The most jobs one `test.job {batch}` submits.
const MAX_TEST_BATCH: u32 = 500;

#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
enum TestJobResult {
    One { job: Box<JobSummary> },
    Batch { jobs: Vec<JobSummary> },
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct JobReleaseArgs {
    job_id: String,
}

/// `test.job`'s body: the handler reads `args` back from the job's spec. A batch's jobs each
/// keep the call without `batch` as the tool call that made them, so `job.retry` runs one job
/// again, not the batch.
async fn test_job(
    ctx: &CallCtx,
    mut args: TestJobArgs,
) -> Result<(TestJobResult, String), ErrorBody> {
    let batch = args.batch.take();
    let raw = serde_json::to_value(&args).expect("test.job arguments serialise");
    let spec = JobSpec {
        kind: TEST_JOB_KIND,
        lane: args.lane,
        priority: args
            .priority
            .unwrap_or_else(|| Priority::for_caller(&ctx.session.caller, false)),
        module: TEST_MODULE.to_string(),
        args: raw.clone(),
        project: args
            .asset
            .as_ref()
            .map(|a| a.project.clone())
            .or_else(|| ctx.project.clone()),
        asset_id: args.asset.as_ref().map(|a| a.asset_id.clone()),
        doc_id: None,
        expected_secs: args.expected_secs.unwrap_or(10),
        expected_output_bytes: 0,
        vram_need_mib: args.vram_need_mib,
        engine: args.engine,
        group: None,
        external_side_effects: args.external_side_effects,
    };
    let Some(n) = batch else {
        let job = ctx.jobs.submit(&ctx.job_caller(), spec).await?;
        let summary = format!("job {} is {}", job.job_id, job.status.wire());
        return Ok((TestJobResult::One { job: Box::new(job) }, summary));
    };
    if !(1..=MAX_TEST_BATCH).contains(&n) {
        return Err(params_invalid(
            ctx,
            format!("batch must be 1–{MAX_TEST_BATCH}, not {n}"),
        ));
    }
    let mut caller = ctx.job_caller();
    if let Some(origin) = &mut caller.origin {
        origin.arguments = raw.clone();
    }
    let specs = (0..n).map(|_| spec.clone()).collect();
    let jobs = ctx.jobs.submit_batch(&caller, specs).await?;
    let summary = format!("{} job(s) in batch {}", jobs.len(), jobs[0].batch_id);
    Ok((TestJobResult::Batch { jobs }, summary))
}

/// Run counters per tool and label.
#[derive(Debug, Default)]
struct Counters(Mutex<HashMap<(&'static str, String), u64>>);

impl Counters {
    /// Counts one more run of `tool` with `label`; returns the new count.
    fn bump(&self, tool: &'static str, label: &str) -> u64 {
        let mut counts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let n = counts.entry((tool, label.to_string())).or_insert(0);
        *n += 1;
        *n
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EchoArgs {
    text: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct EchoResult {
    text: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct WriteArgs {
    label: String,
    #[serde(default)]
    fail: bool,
    /// Adds a `padding` string of this many bytes to the result.
    #[serde(default)]
    pad: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
struct WriteResult {
    label: String,
    executions: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    padding: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BlockArgs {
    gate: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct BlockResult {
    gate: String,
    executions: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EmitArgs {
    /// Published on `test:<topic>`.
    topic: String,
    data: serde_json::Value,
}

#[derive(Debug, Serialize, JsonSchema)]
struct EmitResult {
    topic: String,
    seq: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct StoreWriteArgs {
    /// Workspace-relative, `/` separators.
    path: String,
    text: String,
    /// `new`, `generated` or a SHA-256 (64 lowercase hex).
    expect: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct StoreWriteResult {
    sha256: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct IngestFile {
    name: String,
    text: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct IngestArgs {
    #[serde(default)]
    project: Option<String>,
    asset_id: String,
    files: Vec<IngestFile>,
    job_line: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
struct IngestResult {
    run_id: String,
    /// The staging handle's folder (removed once the run is committed).
    staging_dir: String,
    /// The run's files, workspace-relative.
    files: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TrashArgs {
    /// Workspace-relative, `/` separators: a file or a folder.
    path: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct TrashResult {
    entry_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FenceArgs {
    /// The file `<ws>\.lilith\fence\<name>` the caller wrote first.
    name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SettingsArgs {
    /// A project slug; omitted: the session's active project.
    #[serde(default)]
    #[expect(dead_code, reason = "the dispatcher resolves the project from it")]
    project: Option<String>,
    /// The request layer: dotted setting keys (or nested mappings) and their values.
    #[serde(default)]
    #[expect(dead_code, reason = "the dispatcher's settings stage reads it")]
    settings: Option<serde_json::Map<String, Value>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

/// What a tool that never returns normally would have returned.
#[derive(Debug, Serialize, JsonSchema)]
struct Nothing {}

#[derive(Debug, Serialize, JsonSchema)]
struct StatePanicResult {
    requested: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DestructiveArgs {
    /// What the call would cost, a decimal string in the display currency.
    #[serde(default)]
    cost: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct DestructiveResult {
    count: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AskEveryoneArgs {
    /// The project its touch names; the call's project when left out.
    #[serde(default)]
    #[expect(dead_code, reason = "only its touch declaration reads it")]
    project: Option<String>,
    /// The asset its touch names.
    #[expect(dead_code, reason = "only its touch declaration reads it")]
    asset_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PanicArgs {
    /// What the panic says (default `test.panic was called`).
    #[serde(default)]
    message: Option<String>,
}

/// `test.panic`'s body.
fn boom(args: PanicArgs) -> Result<(Nothing, String), ErrorBody> {
    match args.message {
        Some(message) => panic!("{message}"),
        None => panic!("test.panic was called"),
    }
}

fn params_invalid(ctx: &CallCtx, message: String) -> ErrorBody {
    ErrorBody::new(&codes::PARAMS_INVALID, message, ctx.trace_id.clone())
}

/// `test.store_write`'s body.
async fn store_write(
    ctx: &CallCtx,
    args: StoreWriteArgs,
) -> Result<(StoreWriteResult, String), ErrorBody> {
    let store = &ctx.workspace()?.store;
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    let rel = WsPath::parse(&args.path).map_err(error)?;
    let expect = match args.expect.as_str() {
        "new" => Expect::New,
        "generated" => Expect::Generated,
        hex if hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) => {
            Expect::Hash(hex.to_string())
        }
        other => {
            return Err(params_invalid(
                ctx,
                format!("expect must be new, generated or a SHA-256, not {other:?}"),
            ));
        }
    };
    let written = store
        .write(
            &rel,
            args.text.into_bytes(),
            expect,
            Writer::of(&ctx.session.caller),
        )
        .await
        .map_err(error)?;
    let summary = format!("wrote {rel}");
    Ok((
        StoreWriteResult {
            sha256: written.sha256,
        },
        summary,
    ))
}

/// `test.trash`'s body: `Store::trash` with the reason `test.trash`.
async fn trash(ctx: &CallCtx, args: TrashArgs) -> Result<(TrashResult, String), ErrorBody> {
    let store = &ctx.workspace()?.store;
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    let rel = WsPath::parse(&args.path).map_err(error)?;
    let record = store.trash(&rel, "test.trash").await.map_err(error)?;
    let summary = format!("moved {rel} to the trash as {}", record.entry_id);
    Ok((
        TrashResult {
            entry_id: record.entry_id,
        },
        summary,
    ))
}

/// `test.ingest_run`'s body (module docs).
async fn ingest_run(ctx: &CallCtx, args: IngestArgs) -> Result<(IngestResult, String), ErrorBody> {
    let store = ctx.workspace()?.store.clone();
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    let project = args.project.unwrap_or_else(|| ctx.project_or_default());
    if !is_slug(&project) {
        return Err(params_invalid(
            ctx,
            format!("{project:?} is not a project slug"),
        ));
    }
    if !is_asset_id(&args.asset_id) {
        return Err(params_invalid(
            ctx,
            format!("{:?} is not an asset id", args.asset_id),
        ));
    }
    if args.files.is_empty() {
        return Err(params_invalid(
            ctx,
            "a run needs at least one file".to_string(),
        ));
    }
    let asset_id = args.asset_id;
    let asset_dir =
        WsPath::parse(&format!("projects/{project}/assets/{asset_id}")).map_err(error)?;
    let manifest_rel = asset_dir
        .join(&format!("{asset_id}.manifest.json"))
        .map_err(error)?;
    let current = match store.read(&manifest_rel).await.map_err(error)? {
        None => None,
        Some(bytes) => std::str::from_utf8(&bytes)
            .ok()
            .and_then(|t| Manifest::parse(t).ok())
            .map(|(m, _)| m),
    };
    let now = store
        .clock()
        .utc_now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    let run_id = store
        .next_run_id(&asset_dir, current.as_ref(), now)
        .await
        .map_err(error)?;

    // Every name is checked before anything is written.
    let mut planned = Vec::with_capacity(args.files.len());
    let mut run_files = Vec::with_capacity(args.files.len());
    for file in args.files {
        if file.name.contains('/') || WsPath::parse(&file.name).is_err() {
            return Err(params_invalid(
                ctx,
                format!("{:?} is not a file name", file.name),
            ));
        }
        let to = asset_dir
            .join(&format!("candidates/{run_id}/{}", file.name))
            .map_err(error)?;
        let bytes = file.text.into_bytes();
        run_files.push(json!({
            "path": format!("candidates/{run_id}/{}", file.name),
            "role": "candidate",
            "sha256": sha256_hex(&bytes),
        }));
        planned.push((file.name, bytes, to));
    }

    let ids = store.ids().clone();
    let (edit_project, edit_asset, edit_run) = (project.clone(), asset_id.clone(), run_id.clone());
    let (edit_rel, created) = (manifest_rel.clone(), lil_schema::time::rfc3339(now));
    let by = crate::pipeline::status_by(&ctx.session.caller);
    let manifest: ManifestEdit = Arc::new(move |m: &mut Manifest| {
        if m.get("asset_id").is_none() {
            *m = Manifest::new(&edit_project, &edit_asset, "image", &ids.uuid());
        }
        let view = m.view();
        change_status(
            m,
            &StatusEvent::CandidateRun,
            by.clone(),
            None,
            None,
            &created,
        )
        .map_err(StoreError::InvalidTransition)?;
        let target = view
            .version
            .map_or_else(|| "1.0.0".to_string(), |v| v.to_string());
        m.push(
            "candidate_runs",
            json!({
                "run_id": edit_run,
                "path": format!("candidates/{edit_run}/"),
                "status": "open",
                "created": created,
                "target_version": target,
                "files": run_files,
                "pinned": false,
            }),
        )
        .map_err(|e| StoreError::manifest_edit(&edit_rel, &e))
    });
    let job_line = args.job_line.then(|| {
        let mut record = serde_json::Map::new();
        record.insert("job_id".into(), Value::from(store.ids().id("j")));
        record.insert("kind".into(), Value::from("ingest"));
        record.insert("project".into(), Value::from(project.as_str()));
        record.insert("asset_id".into(), Value::from(asset_id.as_str()));
        record.insert("run_id".into(), Value::from(run_id.as_str()));
        record
    });

    // As an engine would: the files go into a staging handle, flushed; then the commit.
    let handle = store.staging_handle().await.map_err(error)?;
    let committed = async {
        let mut outputs = Vec::with_capacity(planned.len());
        for (name, bytes, to) in planned {
            let (dir, file, fp) = (handle.dir.clone(), name.clone(), store.failpoints().clone());
            let staged =
                tokio::task::spawn_blocking(move || fsops::write_temp(&dir, &file, &bytes, &fp))
                    .await
                    .unwrap_or_else(|e| {
                        Err(std::io::Error::other(format!("the write stopped: {e}")))
                    })
                    .map_err(|e| {
                        ErrorBody::new(
                            &codes::STORE_IO,
                            format!("the staged file {name} can't be written: {e}"),
                            ctx.trace_id.clone(),
                        )
                    })?;
            outputs.push(OutputMove { from: staged, to });
        }
        store
            .commit(CommitOp {
                outputs,
                moved: Vec::new(),
                removed: Vec::new(),
                manifest: Some((manifest_rel, manifest)),
                job_line,
                progress: None,
                who: Writer::of(&ctx.session.caller),
            })
            .await
            .map_err(error)
    }
    .await;
    let staging_dir = handle.dir.display().to_string();
    // Given back either way: an emptied handle goes, one that still holds files stays as an
    // orphan.
    let released = store.release_handle(handle).await;
    let report = committed?;
    released.map_err(error)?;
    let files: Vec<String> = report
        .outputs
        .iter()
        .map(|w| w.path.as_str().to_string())
        .collect();
    let summary = format!("ingested {} file(s) as {run_id}", files.len());
    Ok((
        IngestResult {
            run_id,
            staging_dir,
            files,
        },
        summary,
    ))
}

/// The most samples one `test.hw_tick` takes.
const MAX_TICK_SAMPLES: u32 = 3600;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct HwTickArgs {
    /// 1–3600.
    samples: u32,
}

/// Registers `test.hw_tick` on `reg`: it advances `telemetry`, which a test channel runs in
/// manual mode, by `samples` samples (each one nominal second) and returns the snapshot after
/// them. Tests never wait for the 1 Hz sampler.
pub fn register_hw_tick(reg: &mut Registry, telemetry: Arc<Telemetry>) {
    reg.register(typed_tool(
        "test.hw_tick",
        "Test channels only: takes `samples` hardware samples now (1-3600; each stands for one second of the fake hardware's script) and returns the Snapshot after them.",
        EffectClass::Write,
        TEST_MODULE,
        move |ctx, args: HwTickArgs| {
            let telemetry = telemetry.clone();
            Box::pin(async move {
                if !(1..=MAX_TICK_SAMPLES).contains(&args.samples) {
                    return Err(ErrorBody::new(
                        &codes::PARAMS_INVALID,
                        format!("samples must be between 1 and {MAX_TICK_SAMPLES}"),
                        ctx.trace_id.clone(),
                    ));
                }
                let snapshot = telemetry.tick(args.samples).await;
                Ok((snapshot, format!("{} sample(s) taken", args.samples)))
            })
        },
    ));
}

/// `test.desktop`'s fullscreen states.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum FullscreenArg {
    No,
    D3d,
    Busy,
    Presentation,
}

/// Who `test.desktop` puts in front.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum ForegroundArg {
    /// A connected verified `ui:*` app's process.
    Suite,
    /// Another process (the core's own).
    Other,
}

/// `test.desktop`'s toasts states: `ready`, `not_yet_shown`, or an unavailable reason.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum ToastsArg {
    Ready,
    NotYetShown,
    DisabledForApp,
    DisabledForUser,
    DisabledByPolicy,
    Elevated,
    NoPlatform,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DesktopArgs {
    #[serde(default)]
    fullscreen: Option<FullscreenArg>,
    #[serde(default)]
    foreground: Option<ForegroundArg>,
    /// `true`: the shortcut is `ok`; `false`: `missing`.
    #[serde(default)]
    shortcut: Option<bool>,
    /// `true`: the handlers are `ok`; `false`: `missing`.
    #[serde(default)]
    handlers: Option<bool>,
    #[serde(default)]
    toasts: Option<ToastsArg>,
    /// `true`: every post fails; `false`: posts work again.
    #[serde(default)]
    post_fails: Option<bool>,
    /// `true`: setting the power request fails while it stays available; `false`: it works
    /// again.
    #[serde(default)]
    power_refused: Option<bool>,
    /// Forget the recorded toasts first.
    #[serde(default)]
    clear: bool,
}

/// One recorded toast operation.
#[derive(Debug, Serialize, JsonSchema)]
struct ToastSeen {
    /// `post` or `remove`.
    op: &'static str,
    tag: String,
    group: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    launch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    silent: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    xml: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct DesktopSeen {
    toasts: Vec<ToastSeen>,
    power_held: bool,
    polls: u32,
}

/// Registers `test.desktop` on `reg` (plan 4a's test contract): it sets `fake`, the test
/// channel's desktop, and returns what it recorded. `foreground: "suite"` puts a process of
/// `apps` in front (`params.invalid` while no verified app is connected); `"other"` the core's
/// own process, which is never an app's. A change of the toasts, the shortcut or the handlers
/// recomputes `store`'s cached notification path, so the core sees it at once.
pub fn register_test_desktop(
    reg: &mut Registry,
    fake: Arc<lil_platform::desktop_fake::FakeDesktop>,
    apps: Arc<crate::desktop::UiApps>,
    store: Arc<crate::desktop::DesktopSettingsStore>,
) {
    use lil_platform::desktop::{Fullscreen, HandlerState, ShortcutState, ToastsState};
    use lil_platform::desktop_fake::ToastOp;
    reg.register(typed_tool(
        "test.desktop",
        "Test channels only: sets the fake desktop (fullscreen no/d3d/busy/presentation, the foreground suite/other, the shortcut and handlers present or missing, the toasts state, the power request refused though available; clear forgets the recorded toasts) and returns the toasts it recorded, whether the power request is held, and how many times the fullscreen state was polled.",
        EffectClass::Write,
        TEST_MODULE,
        move |ctx, args: DesktopArgs| {
            let (fake, apps, store) = (fake.clone(), apps.clone(), store.clone());
            Box::pin(async move {
                let path_changed =
                    args.shortcut.is_some() || args.handlers.is_some() || args.toasts.is_some();
                if let Some(f) = args.fullscreen {
                    fake.set_fullscreen(match f {
                        FullscreenArg::No => Fullscreen::No,
                        FullscreenArg::D3d => Fullscreen::D3d,
                        FullscreenArg::Busy => Fullscreen::Busy,
                        FullscreenArg::Presentation => Fullscreen::Presentation,
                    });
                }
                match args.foreground {
                    None => {}
                    Some(ForegroundArg::Other) => fake.set_foreground(Some(std::process::id())),
                    Some(ForegroundArg::Suite) => {
                        let Some(pid) = apps.pids().first().copied() else {
                            return Err(ErrorBody::new(
                                &codes::PARAMS_INVALID,
                                "foreground \"suite\" needs a connected verified app",
                                ctx.trace_id.clone(),
                            ));
                        };
                        fake.set_foreground(Some(pid));
                    }
                }
                if let Some(ok) = args.shortcut {
                    fake.set_shortcut(if ok {
                        ShortcutState::Ok
                    } else {
                        ShortcutState::Missing
                    });
                }
                if let Some(ok) = args.handlers {
                    fake.set_handlers(if ok {
                        HandlerState::Ok
                    } else {
                        HandlerState::Missing
                    });
                }
                if let Some(t) = args.toasts {
                    fake.set_toasts_state(match t {
                        ToastsArg::Ready => ToastsState::Ready,
                        ToastsArg::NotYetShown => ToastsState::NotYetShown,
                        ToastsArg::DisabledForApp => ToastsState::Unavailable("disabled_for_app"),
                        ToastsArg::DisabledForUser => {
                            ToastsState::Unavailable("disabled_for_user")
                        }
                        ToastsArg::DisabledByPolicy => {
                            ToastsState::Unavailable("disabled_by_policy")
                        }
                        ToastsArg::Elevated => ToastsState::Unavailable("elevated"),
                        ToastsArg::NoPlatform => ToastsState::Unavailable("no_platform"),
                    });
                }
                if let Some(fails) = args.post_fails {
                    fake.set_post_fails(fails);
                }
                if let Some(refused) = args.power_refused {
                    fake.set_power_refused(refused);
                }
                if args.clear {
                    fake.clear();
                }
                if path_changed {
                    let _ = tokio::task::spawn_blocking(move || store.notification_path(true)).await;
                }
                let toasts: Vec<ToastSeen> = fake
                    .records()
                    .into_iter()
                    .map(|r| ToastSeen {
                        op: match r.op {
                            ToastOp::Post => "post",
                            ToastOp::Remove => "remove",
                        },
                        tag: r.tag,
                        group: r.group,
                        title: r.title,
                        body: r.body,
                        launch: r.launch,
                        silent: r.silent,
                        xml: r.xml,
                    })
                    .collect();
                let seen = DesktopSeen {
                    power_held: fake.power_held(),
                    polls: fake.polls(),
                    toasts,
                };
                let summary = format!("{} toast operation(s) recorded", seen.toasts.len());
                Ok((seen, summary))
            })
        },
    ));
}

/// Registers the test-channel tools on `reg`. `test.block` waits on `gates`;
/// `test.state_panic` panics the actor of `states`' suite database.
pub fn register_test_tools(reg: &mut Registry, gates: Arc<TestGates>, states: Arc<StateRegistry>) {
    let counters = Arc::new(Counters::default());
    let release_gates = gates.clone();
    let facts_gates = gates.clone();

    reg.register(typed_tool(
        "test.echo",
        "Test channels only: returns its text.",
        EffectClass::Read,
        TEST_MODULE,
        |_ctx, args: EchoArgs| {
            Box::pin(async move {
                let summary = format!("echoed {} characters", args.text.chars().count());
                Ok((EchoResult { text: args.text }, summary))
            })
        },
    ));

    let write_counters = counters.clone();
    reg.register(typed_tool(
        "test.write",
        "Test channels only: a write that counts its runs per label. `fail: true` returns params.invalid; `pad: n` adds n bytes of padding to the result.",
        EffectClass::Write,
        TEST_MODULE,
        move |ctx, args: WriteArgs| {
            let executions = write_counters.bump("test.write", &args.label);
            Box::pin(async move {
                if args.fail {
                    return Err(ErrorBody::new(
                        &codes::PARAMS_INVALID,
                        "test.write was asked to fail",
                        ctx.trace_id.clone(),
                    ));
                }
                let summary = format!("run {executions}");
                Ok((
                    WriteResult {
                        label: args.label,
                        executions,
                        padding: "p".repeat(args.pad),
                    },
                    summary,
                ))
            })
        },
    ));

    let block_counters = counters.clone();
    // It waits on its gate by design: its span has no slow-operation budget.
    reg.register(waiting(typed_tool(
        "test.block",
        "Test channels only: a write that waits until an in-process test opens its gate.",
        EffectClass::Write,
        TEST_MODULE,
        move |_ctx, args: BlockArgs| {
            let gates = gates.clone();
            let counters = block_counters.clone();
            Box::pin(async move {
                gates.wait(&args.gate).await;
                let executions = counters.bump("test.block", &args.gate);
                Ok((
                    BlockResult {
                        gate: args.gate,
                        executions,
                    },
                    format!("run {executions}"),
                ))
            })
        },
    )));

    reg.register(typed_tool(
        "test.panic",
        "Test channels only: panics (QA-012).",
        EffectClass::Read,
        TEST_MODULE,
        |_ctx, args: PanicArgs| Box::pin(async move { boom(args) }),
    ));

    reg.register(typed_tool(
        "test.state_panic",
        "Test channels only: makes the suite state actor panic, which stops the core (QA-012).",
        EffectClass::Read,
        TEST_MODULE,
        move |_ctx, _args: NoArgs| {
            let states = states.clone();
            Box::pin(async move {
                states.suite().panic_actor().await;
                Ok((
                    StatePanicResult { requested: true },
                    "the suite state actor was asked to panic".to_string(),
                ))
            })
        },
    ));

    let destructive_counters = counters.clone();
    let ask_counters = counters;
    reg.register_with(
        typed_tool(
            "test.ask_everyone",
            "Test channels only: a destructive tool that asks every caller, your own app's calls too, and only counts its runs. Its touch is the asset folder; its facts are what the test set.",
            EffectClass::Destructive,
            TEST_MODULE,
            move |_ctx, _args: AskEveryoneArgs| {
                let count = ask_counters.bump("test.ask_everyone", "");
                Box::pin(async move { Ok((DestructiveResult { count }, format!("run {count}"))) })
            },
        ),
        ToolMeta {
            confirm_policy: ConfirmPolicy::EveryCaller,
            touches: vec![TouchDecl {
                template: "projects/{project}/assets/{asset_id}/",
                access: TouchAccess::Delete,
            }],
            facts: Some(facts_fn(move |_input| {
                let facts = facts_gates.facts().map_err(|message| {
                    ErrorBody::new(&codes::STATE_UNAVAILABLE, message, "")
                });
                Box::pin(std::future::ready(facts))
            })),
            stored: None,
            finished: None,
            replay: None,
        },
    );

    reg.register(typed_tool(
        "test.destructive",
        "Test channels only: a destructive tool that only counts its runs. `cost` is a decimal string.",
        EffectClass::Destructive,
        TEST_MODULE,
        move |ctx, args: DestructiveArgs| {
            // A cost that isn't a non-negative decimal is refused before anything runs (it
            // would credit the caps).
            let bad = args.cost.as_deref().is_some_and(|c| {
                lil_schema::money::Money::parse_decimal(c)
                    .map_or(true, |m| m < lil_schema::money::Money::ZERO)
            });
            if bad {
                let error = ErrorBody::new(
                    &codes::PARAMS_INVALID,
                    "cost must be a non-negative decimal string",
                    ctx.trace_id.clone(),
                );
                return Box::pin(std::future::ready(Err(error)));
            }
            let count = destructive_counters.bump("test.destructive", "");
            Box::pin(async move { Ok((DestructiveResult { count }, format!("run {count}"))) })
        },
    ));

    reg.register(typed_tool(
        "test.store_write",
        "Test channels only: writes `text` to `path` in the session's workspace through the store, checked against `expect` (new, generated or a SHA-256).",
        EffectClass::Write,
        TEST_MODULE,
        |ctx, args: StoreWriteArgs| Box::pin(store_write(ctx, args)),
    ));

    reg.register(typed_tool(
        "test.ingest_run",
        "Test channels only: writes `files` into a staging handle as an engine would, then commits them as one candidate run of the asset.",
        EffectClass::Write,
        TEST_MODULE,
        |ctx, args: IngestArgs| Box::pin(ingest_run(ctx, args)),
    ));

    reg.register(typed_tool(
        "test.trash",
        "Test channels only: moves `path` (a file or folder in the session's workspace) to the workspace trash through the store.",
        EffectClass::Write,
        TEST_MODULE,
        |ctx, args: TrashArgs| Box::pin(trash(ctx, args)),
    ));

    reg.register(typed_tool(
        "test.watch_fence",
        "Test channels only: returns once the workspace's first reconcile has finished and the watcher has handled the file `.lilith/fence/<name>` and everything before it.",
        EffectClass::Read,
        TEST_MODULE,
        |ctx, args: FenceArgs| {
            Box::pin(async move {
                let open = ctx.workspace()?;
                open.index.ready().await;
                if let Some(watch) = &open.watch {
                    watch.fence(&args.name).await;
                }
                Ok((Nothing {}, format!("fence {} passed", args.name)))
            })
        },
    ));

    reg.register(typed_tool(
        "test.settings",
        "Test channels only: returns the call's resolved settings with their sources. `settings` is the request layer of the settings cascade.",
        EffectClass::Read,
        TEST_MODULE,
        |ctx, _args: SettingsArgs| {
            Box::pin(async move {
                let summary = format!("{} settings", ctx.settings.values.len());
                Ok((ctx.settings.clone(), summary))
            })
        },
    ));

    reg.register(with_estimate_key(
        typed_tool(
            "test.job",
            "Test channels only: submits a test.job job in `lane`. `gated` holds it until test.job_release; `fail` makes it fail (transient_2, final or disk_full) or end as done with a part of its work (stopped); `estimate_key` (default test) is its jobs' estimate key.",
            EffectClass::Write,
            TEST_MODULE,
            |ctx, args: TestJobArgs| Box::pin(test_job(ctx, args)),
        ),
        |args| {
            Some(EstimateKey {
                kind: TEST_JOB_KIND,
                key: test_job_key(args),
            })
        },
    ));

    reg.register(typed_tool(
        "test.job_release",
        "Test channels only: lets the gated test.job `job_id` go on.",
        EffectClass::Write,
        TEST_MODULE,
        move |_ctx, args: JobReleaseArgs| {
            release_gates.open(&job_gate(&args.job_id));
            Box::pin(async move { Ok((Nothing {}, format!("released {}", args.job_id))) })
        },
    ));

    reg.register(typed_tool(
        "test.emit",
        "Test channels only: publishes `data` as an event on the topic `test:<topic>`.",
        EffectClass::Read,
        TEST_MODULE,
        |ctx, args: EmitArgs| {
            Box::pin(async move {
                let topic = format!("{TEST_MODULE}:{}", args.topic);
                if !is_valid_topic(&topic) {
                    return Err(ErrorBody::new(
                        &codes::PARAMS_INVALID,
                        format!("{topic:?} is not a valid topic name"),
                        ctx.trace_id.clone(),
                    ));
                }
                let seq = ctx.events.publish(&topic, args.data);
                let summary = format!("published {topic} seq {seq}");
                Ok((EmitResult { topic, seq }, summary))
            })
        },
    ));
}
