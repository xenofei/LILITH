//! The `comfy.prompt` jobs (Appendix F "ComfyUI client", "Retries and recovery"; ARCH-021,
//! ARCH-033, ARCH-060, ARCH-069, ARCH-072, ARCH-080, CORE-065, CORE-120, CORE-123, CORE-128,
//! CORE-130, QA-009): one ComfyUI prompt per job, in the `gpu-heavy` lane, so the suite has at
//! most one prompt pending in ComfyUI at a time (CORE-123). Arguments `{graph,
//! preview_method?, inputs?}`; an input `{node, input, path}` is a file inside the job's
//! workspace or its cache folder ([`confine_input`]), uploaded once by content hash
//! ([`super::uploads`]); its upload name becomes `graph[node].inputs[input]`.
//!
//! An attempt:
//! 1. **What an earlier attempt sent** (CORE-120). The `jobs` row's `external_id` is read back
//!    (and is known to the shutdown step at once): a prompt ComfyUI still has is followed, one
//!    that succeeded is ingested from `/history`. Any other is replaced by a new prompt for a
//!    local job; a job with **external side effects** (paid or hosted work) ends `Unknown`
//!    (`interrupted_unknown`) instead and is never posted again (CORE-128, ruling P3-R21).
//! 2. **A new prompt.** The graph is checked first ([`super::graph`]): partner nodes are
//!    `comfyui.partner_nodes` (until plan 6b), model files missing from the refreshed
//!    inventory `comfyui.execution_failed`, both before anything is uploaded or posted. Every
//!    `SaveImage`-type node's `filename_prefix` (linked or not) becomes
//!    `lil_<first 16 hex of the job id>_` ([`prefix_outputs`]); the inputs are checked, then
//!    uploaded; the websocket is opened; a UUID is minted and persisted as the row's
//!    `external_id` (the row is `submitting` already) before `POST /prompt` with the channel's
//!    stable `client_id` and `extra_data.preview_method` (default `"taesd"`). A POST that
//!    fails without an answer, or with 429 or 5xx, is followed by a look at `/api/jobs/{id}`
//!    and `/history/{id}` before anything else: a prompt that arrived is followed. It is posted
//!    once more only when it provably wasn't sent (no connection, or 429/503), or, for a local
//!    job, when the look finds it gone; otherwise a job with external side effects ends
//!    `Unknown`. A `400` fails the job at once with `comfyui.execution_failed` and the reply's
//!    node errors as untrusted detail ([`rejection_detail`]).
//! 3. **Following it**: `queued_in_engine` once posted, `executing` at `execution_start` (the
//!    watchdog's start), progress from `progress`, previews of at most 1 MB while it executes
//!    on `preview:<job_id>` as `{format, data_b64}`. The websocket is backed by a look at the
//!    prompt every 2 s. ComfyUI not answering is never taken for a lost prompt, except when
//!    the core's own (owned) engine has stopped.
//! 4. **The end.** Success: `ingesting`, the outputs from `/history` (names checked first,
//!    [`safe_name`]) streamed through `/view` into the staging handle
//!    ([`super::salvage::Staging`]); an output named like Claude Code's instructions or
//!    settings is left in ComfyUI for a job that isn't yours, with a warning that names it
//!    (`instruction_surface`; CORE-040). Each staged file is verified (size, and the staged
//!    file's SHA-256 equal to the stream's); only then, with `root` known, each ComfyUI-side
//!    copy **with the job's prefix** is removed. The executed graph comes from `/history`.
//!    Every attempt that executed reports its window (from `execution_start`, with the
//!    engine's processes) through [`JobCtx::add_window`], whatever its outcome (CORE-065); a
//!    success's is also in
//!    [`JobDone::windows`]. An `execution_error` is `comfyui.execution_failed` with ComfyUI's
//!    text as untrusted detail (ARCH-060); CUDA out of memory ([`is_oom`]) posts `/free`,
//!    re-reads the VRAM and, for a local job, is retried while `attempt <= OOM_RETRIES`; it
//!    then fails with `comfyui.out_of_memory` and the advice [`OOM_ADVICE`] (ARCH-072,
//!    CORE-163). An `execution_interrupted`, a prompt
//!    `/api/jobs` reports `cancelled`, or a queued prompt that disappears while the websocket
//!    stays connected (ComfyUI did not restart), when the job didn't ask for it, was an outside
//!    cancel: `comfyui.execution_failed`, "cancelled from outside the suite", never retried
//!    (ARCH-069). A prompt ComfyUI lost in a restart (absent from `/api/jobs`, `/history` and
//!    `/queue` after the websocket closed) makes the job interrupted, with the outputs already
//!    written salvaged by the prefix ([`super::salvage::salvage`]); the runner re-runs an
//!    `agent` job once, unless it has external side effects (CORE-128).
//!
//! **Plan 4a's job fields** (CORE-117; Appendix G "Jobs"): the phase follows the class type of
//! the node ComfyUI reports `executing` ([`phase_of`]), and is `ingesting` from
//! `execution_success` until the outputs are staged; each `executing` and `progress` is a sign
//! of life, and a node is `indeterminate` until it reports measurable progress; the nodes of
//! `execution_cached` are the job's `cache_hit_nodes`, and when every node of the prompt but its
//! output nodes (those with a `filename_prefix`, which always run again) was cached the job is
//! `all_cached`; the GPU adapter's name is its `engine_device`.
//!
//! **Withdrawal** ([`ComfyWithdraw`], CORE-160; plan 4a ruling, 2026-10-24): a paused lane's
//! suite prompt is taken out of ComfyUI's queue only while `/queue` lists it pending, with
//! `POST /queue {"delete"}` (which never touches a running prompt, so one that started in
//! between runs on), under the same lock as the POST and the cancel; `/api/jobs/{id}` then
//! says whether it is gone (asked again a few times when ComfyUI can't say; never seen gone,
//! it isn't withdrawn). The attempt ignores its prompt's disappearance and ends when the
//! runner tells it; the old id is kept in the row's `withdrawn_id`, and the job's next attempt,
//! in this core run or after a restart, asks about it (`/api/jobs/{old}`, `/history/{old}`)
//! before it posts a new one, and follows it if it is still there (CORE-120). A paused lane's
//! job that hasn't posted yet is held at the POST ([`JobCtx::hold_if_paused`]). A retry that
//! waits out the prompt of the job it re-runs withdraws that prompt the same way while its lane
//! is paused (Appendix H "Jobs"): at most once per attempt, never one of a job with external side
//! effects, and one that started runs on (`wait_out`).
//!
//! **Cancel** ([`JobHandler::cancel_in_engine`]) posts `POST /api/jobs/{id}/cancel` once, never
//! `/interrupt` (ARCH-021); the POST and the cancel take one lock, so a prompt is either never
//! posted or cancelled after it was. The `CancelEnginePrompts` shutdown step
//! ([`SuitePrompts::cancel_all`]) cancels every suite prompt the same way and closes the gate:
//! no attempt starts or posts after it, and such a job ends interrupted. A prompt an attempt
//! abandons (it ends `Unknown`) is cancelled too, best effort, so it never runs on behind the
//! suite's back.

mod args;
mod attempt;
mod earlier;
mod ending;
mod errors;
mod follow;
mod ingest;
mod inputs;
mod live;
mod withdraw;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::Duration;

use lil_protocol::{CodeSpec, codes};
use serde_json::Value;

use super::client::ComfyClient;
use super::supervisor::{Comfy, ComfyEndpoint};
use super::uploads::Uploads;
use crate::engines::Engines;
use crate::jobs::{
    EngineKind, JobCtx, JobDone, JobFailure, JobFuture, JobHandler, cancelled_error,
};
use args::job_prefix;
use earlier::earlier_prompt;
use errors::{error, stopping, untrusted};
use live::{Live, cancel_if_it_lands_late, send_cancel};

pub use args::{
    DEFAULT_EXPECTED_OUTPUT_BYTES, DEFAULT_EXPECTED_SECS, DEFAULT_PREVIEW_METHOD, PromptArgs,
    PromptInput, comfy_estimate_key, judged_nodes, prefix_outputs, prompt_spec,
};
pub use ending::{OOM_ADVICE, OOM_ADVICE_PAID, OOM_RETRIES};
pub(crate) use errors::output_tail_detail;
pub use errors::{MAX_DETAIL_BYTES, MAX_NODE_ERRORS, is_oom, rejection_detail};
pub use follow::{INGESTING_PHASE, phase_of};
pub use ingest::safe_name;
pub use inputs::confine_input;
pub(crate) use live::SuitePrompts;
pub use withdraw::ComfyWithdraw;

/// The job kind.
pub const PROMPT_KIND: &str = "comfy.prompt";

/// Tells the telemetry, when dropped, that a job's attempt on the engine ended (a panic or an
/// early return ends it too).
struct JobEndedGuard<'a> {
    comfy: &'a Comfy,
    job_id: &'a str,
}

impl Drop for JobEndedGuard<'_> {
    fn drop(&mut self) {
        self.comfy.job_ended(self.job_id);
    }
}

/// Waits until `cancel` turns `true`; never ready when its sender is gone while it is `false`.
async fn cancel_set(cancel: &mut tokio::sync::watch::Receiver<bool>) {
    if cancel.wait_for(|c| *c).await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// Runs `comfy.prompt` jobs (module docs).
#[derive(Debug)]
pub struct ComfyPromptHandler {
    engines: Weak<Engines>,
}

impl ComfyPromptHandler {
    pub fn new(engines: Weak<Engines>) -> ComfyPromptHandler {
        ComfyPromptHandler { engines }
    }
}

impl JobHandler for ComfyPromptHandler {
    fn kind(&self) -> &'static str {
        PROMPT_KIND
    }

    /// Its graph's [`comfy_estimate_key`].
    fn estimate_key(&self, args: &Value) -> Option<String> {
        args.get("graph").map(comfy_estimate_key)
    }

    fn run<'a>(&'a self, job: &'a JobCtx) -> JobFuture<'a, Result<JobDone, JobFailure>> {
        Box::pin(async move {
            let Some(engines) = self.engines.upgrade() else {
                return Err(JobFailure::Final(error(
                    &codes::CORE_BUG,
                    "The engines are gone. This is a bug in LILITH.",
                    job,
                )));
            };
            let comfy = engines.comfy().clone();
            // The shutdown step's gate: no attempt starts after it (ARCH-021 step 2).
            let Some(guard) = comfy.prompts().enter(&job.id) else {
                return Err(stopping(job));
            };
            let args: PromptArgs = serde_json::from_value(job.spec.args.clone()).map_err(|e| {
                JobFailure::Final(error(
                    &codes::PARAMS_INVALID,
                    format!("comfy.prompt arguments: {e}"),
                    job,
                ))
            })?;
            let external = job.spec.external_side_effects;
            // An owned start can take minutes: a cancel ends the attempt at once, and the start,
            // the engine's and shared by every job, goes on in its task.
            let mut start = {
                let engines = engines.clone();
                tokio::spawn(async move { engines.ensure_ready(EngineKind::ComfyUi).await })
            };
            let mut cancel = job.cancel.clone();
            let ready = tokio::select! {
                biased;
                () = cancel_set(&mut cancel) => {
                    return Err(JobFailure::Final(cancelled_error(&job.trace_id)));
                }
                ready = &mut start => ready.unwrap_or_else(|e| {
                    Err(error(
                        &codes::CORE_BUG,
                        format!("ComfyUI's readiness check ended: {e}. This is a bug in LILITH."),
                        job,
                    ))
                }),
            };
            let endpoint = match ready {
                Ok(endpoint) => endpoint,
                Err(mut e) => {
                    e.trace_id.clone_from(&job.trace_id);
                    // An earlier prompt with external side effects that can't be looked at is
                    // unknown (fail closed, CORE-128); so is a row that can't be read.
                    let earlier = match earlier_prompt(job).await {
                        Ok(earlier) => earlier.external_id.is_some(),
                        Err(failure) if external => return Err(failure),
                        Err(_) => false,
                    };
                    return Err(if external && earlier {
                        JobFailure::Unknown(e)
                    } else if e.code == codes::COMFYUI_UNREACHABLE.code {
                        JobFailure::Retryable(e)
                    } else {
                        JobFailure::Final(e)
                    });
                }
            };
            let client = comfy.prompt_client(|| job.uuid()).await.map_err(|mut e| {
                e.trace_id.clone_from(&job.trace_id);
                JobFailure::Final(e)
            })?;
            let classes = args
                .graph
                .as_object()
                .map(|nodes| {
                    nodes
                        .iter()
                        .map(|(id, n)| {
                            let class = n.get("class_type").and_then(Value::as_str);
                            (id.clone(), class.unwrap_or_default().to_string())
                        })
                        .collect()
                })
                .unwrap_or_default();
            let mut attempt = Attempt {
                job,
                comfy: &comfy,
                client,
                uploads: Uploads::new(comfy.suite_state(), comfy.clock.clone()),
                endpoint,
                live: guard.live.clone(),
                external,
                prefix: job_prefix(&job.id),
                uploaded: Vec::new(),
                node: None,
                last_progress: None,
                started: None,
                accepted: false,
                abandoned: false,
                graph: args.graph.clone(),
                classes,
                cached: HashSet::new(),
            };
            // The attempt's run on the engine is over however it ends (a panic included): the
            // fit signal's job ends (ARCH-071).
            let ended = JobEndedGuard {
                comfy: &comfy,
                job_id: job.id.as_str(),
            };
            let mut result = attempt.run(args).await;
            drop(ended);
            // CORE-128: work with external side effects that ComfyUI accepted is never retried
            // automatically; what can't be accounted for is unknown.
            if external
                && attempt.accepted
                && let Err(JobFailure::Retryable(e)) = result
            {
                result = Err(JobFailure::Unknown(e));
            }
            // A prompt the attempt abandons doesn't run on behind the suite's back.
            if matches!(result, Err(JobFailure::Unknown(_))) || attempt.abandoned {
                send_cancel(&attempt.live, &attempt.client, job.id.as_str()).await;
                let prompt_id = attempt.live.posted.lock().await.prompt_id.clone();
                if let Some(prompt_id) = prompt_id {
                    cancel_if_it_lands_late(attempt.client.clone(), prompt_id, job.id.to_string());
                }
            }
            for name in &attempt.uploaded {
                attempt.uploads.release(name).await;
            }
            drop(guard);
            result
        })
    }

    fn cancel_in_engine<'a>(&'a self, job: &'a JobCtx) -> JobFuture<'a, ()> {
        Box::pin(async move {
            let Some(engines) = self.engines.upgrade() else {
                return;
            };
            let comfy = engines.comfy();
            let (Some(live), Some(client)) = (comfy.prompts().get(&job.id), comfy.client()) else {
                return;
            };
            send_cancel(&live, client, job.id.as_str()).await;
        })
    }
}

/// One attempt of one job.
struct Attempt<'a> {
    job: &'a JobCtx,
    comfy: &'a Arc<Comfy>,
    client: ComfyClient,
    uploads: Uploads,
    endpoint: ComfyEndpoint,
    live: Arc<Live>,
    /// The job has external side effects (paid or hosted work, CORE-128).
    external: bool,
    /// The job's filename prefix.
    prefix: String,
    /// The uploads this attempt holds a reference to.
    uploaded: Vec<String>,
    /// The node `executing` names (progress events carry it).
    node: Option<String>,
    /// The progress last reported, so `progress` and `progress_state` of one step report it
    /// once.
    last_progress: Option<(u64, u64, Option<String>)>,
    /// When the prompt's `execution_start` came (the core's monotonic clock).
    started: Option<Duration>,
    /// ComfyUI has (or had) the attempt's prompt.
    accepted: bool,
    /// The attempt leaves its prompt behind (a fail point stopped it after the POST).
    abandoned: bool,
    /// The class type of each node of the job's graph, by node id (the phase, Appendix G).
    classes: HashMap<String, String>,
    /// The nodes ComfyUI served from its cache.
    cached: HashSet<String>,
    /// The job's graph as it came (`all_cached` judges the nodes ComfyUI executes).
    graph: Value,
}

impl Attempt<'_> {
    fn cancelled(&self) -> bool {
        *self.job.cancel.borrow()
    }

    fn shut(&self) -> bool {
        self.live.shutdown.load(Ordering::SeqCst)
    }

    /// A pause withdrew (or is withdrawing) the prompt (module docs, "Withdrawal").
    fn withdrawn(&self) -> bool {
        self.live.withdrawn.load(Ordering::SeqCst)
    }

    /// `Unknown`: whether the work ran (and was charged) can't be told (CORE-128).
    fn unknown(&self, spec: &CodeSpec, message: &str, text: Option<&str>) -> JobFailure {
        let e = error(spec, message, self.job);
        JobFailure::Unknown(match text {
            Some(text) => untrusted(e, text),
            None => e,
        })
    }
}
