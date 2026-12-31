//! One ComfyUI prompt run for a job of any kind ([`run_prompt`]), and its cancel
//! ([`cancel_prompt`]): what a handler's `run` and `cancel_in_engine` call.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Weak};

use lil_protocol::codes;
use serde_json::Value;

use super::args::{PromptArgs, job_prefix};
use super::earlier::earlier_prompt;
use super::errors::{error, stopping};
use super::keep::{Keep, Left};
use super::live::{LiveGuard, cancel_if_it_lands_late, send_cancel};
use super::{Attempt, cancel_set};
use crate::engines::Engines;
use crate::engines::comfyui::salvage;
use crate::engines::comfyui::supervisor::Comfy;
use crate::engines::comfyui::uploads::Uploads;
use crate::jobs::{EngineKind, JobCtx, JobDone, JobFailure, JobId, cancelled_error};

/// One output of a prompt, copied into the job's staging folder and verified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedOutput {
    /// The graph's node that made it. The outputs come in no promised order, so this is what
    /// tells whose picture it is.
    pub node: String,
    /// The staged file (absolute).
    pub path: PathBuf,
    pub sha256: String,
}

/// What a prompt left its job.
#[derive(Debug)]
pub struct PromptRun {
    /// The job's result as a `comfy.prompt` job gives it: `structured` holds the graph that ran.
    pub done: JobDone,
    /// The files of `done.artifacts`, in the same order, each with its node.
    pub files: Vec<StagedOutput>,
    /// Why the prompt ended before its last output, when the job keeps what was made until then
    /// ([`Keep::WhatWasMade`]): always [`JobFailure::Final`], `job.cancelled` for a cancel, with
    /// no "Retry the job" among its fixes. `None`: the prompt worked.
    pub stopped: Option<JobFailure>,
}

/// An attempt that ended without a result.
#[derive(Debug)]
pub struct PromptFailure {
    /// How it ended; the runner decides what follows.
    pub failure: JobFailure,
    /// What it says of the job's files in ComfyUI's output folder. A job whose last attempt left
    /// them unwanted, and which ends without another, has them removed by [`remove_outputs`].
    pub left: Left,
}

impl From<PromptFailure> for JobFailure {
    fn from(ended: PromptFailure) -> JobFailure {
        ended.failure
    }
}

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

/// The engines and the job's place among the suite's prompts, or why no attempt starts: the
/// first thing an attempt asks.
pub(super) fn enter(
    engines: &Weak<Engines>,
    job: &JobCtx,
) -> Result<(Arc<Engines>, LiveGuard), JobFailure> {
    let Some(engines) = engines.upgrade() else {
        return Err(JobFailure::Final(error(
            &codes::CORE_BUG,
            "The engines are gone. This is a bug in LILITH.",
            job,
        )));
    };
    // The shutdown step's gate: no attempt starts after it (ARCH-021 step 2).
    match engines.comfy().prompts().enter(&job.id) {
        Some(guard) => Ok((engines, guard)),
        None => Err(stopping(job)),
    }
}

/// One attempt of `job` at the prompt of `args` (module docs of [`super`]). `keep` says what
/// becomes of the outputs made before the prompt was stopped. The kind's `cancel_in_engine`
/// calls [`cancel_prompt`]; its jobs run in the `gpu-heavy` lane with ComfyUI as their engine.
///
/// # Errors
/// How the attempt ended without a result; the runner decides what follows, as for every job.
pub async fn run_prompt(
    engines: &Weak<Engines>,
    job: &JobCtx,
    args: PromptArgs,
    keep: Keep,
) -> Result<PromptRun, PromptFailure> {
    let mut left = Left::AsBefore;
    let result = run_attempt(engines, job, args, keep, &mut left).await;
    result.map_err(|failure| PromptFailure { failure, left })
}

/// [`run_prompt`], which hears in `left` what the attempt says of the job's files.
async fn run_attempt(
    engines: &Weak<Engines>,
    job: &JobCtx,
    args: PromptArgs,
    keep: Keep,
    left: &mut Left,
) -> Result<PromptRun, JobFailure> {
    let (engines, guard) = enter(engines, job)?;
    let comfy = engines.comfy().clone();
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
        keep,
        ran: false,
        listed: None,
        left: Left::AsBefore,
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
    attempt.remove_left_behind(&result).await;
    // An attempt that ended the job has decided that itself.
    *left = if attempt.ends_job(&result) || attempt.shut() {
        Left::Stays
    } else {
        attempt.left
    };
    for name in &attempt.uploaded {
        attempt.uploads.release(name).await;
    }
    drop(guard);
    result
}

/// Removes what the attempts of `job` left directly in ComfyUI's output folder, by the job's own
/// prefix, and nothing else there. For a job that ended, and whose last attempt left its files
/// [`Left::Unwanted`].
pub async fn remove_outputs(engines: &Weak<Engines>, job: &JobId) {
    let engines = engines.upgrade();
    let config = engines.as_ref().and_then(|e| e.comfy().config());
    if let Some(root) = config.and_then(|c| c.root.as_ref()) {
        salvage::remove_left_behind(root, &job_prefix(job), HashSet::new()).await;
    }
}

/// Cancels `job`'s own prompt in ComfyUI, once, and nothing else there (module docs of
/// [`super`], "Cancel").
pub async fn cancel_prompt(engines: &Weak<Engines>, job: &JobCtx) {
    let Some(engines) = engines.upgrade() else {
        return;
    };
    let comfy = engines.comfy();
    let (Some(live), Some(client)) = (comfy.prompts().get(&job.id), comfy.client()) else {
        return;
    };
    send_cancel(&live, client, job.id.as_str()).await;
}
