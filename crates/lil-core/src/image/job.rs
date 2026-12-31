//! What every job that has ComfyUI draw pictures does (Appendix H "Picture jobs"; PFP-R1 to PFP-R6,
//! CORE-023): it makes sure of the model files, sends one graph, and has what came back recorded as
//! one candidate run ([`round`]). A kind of job says what it draws and how it is recorded
//! ([`Draw`]); the rest is [`PictureHandler`]'s and [`done`]'s.
//!
//! A prompt that was stopped after its first picture leaves a job that is done with what it has
//! ([`Keep::WhatWasMade`]), and says so in its result and in [`JobDone::stopped`].
//!
//! **What stays in ComfyUI's folder.** An attempt that ends its job removes what the earlier ones
//! left there, and its own pictures once their copies are verified. A job that ends between two
//! attempts (cancelled while it waits, or out of retries) has no attempt to do that, so the
//! handler notes after each one whether anybody still wants the files, and the job's completion
//! removes them. When in doubt they stay.

mod round;

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use lil_protocol::{ErrorBody, Outcome, ToolOutput, codes};
use lil_schema::model_profile::{AddOn, ModelProfile, ProfileFile};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use self::round::round;
pub(super) use self::round::{Asker, Drawn};
use super::{IMAGE_MODULE, Installed, check};
use crate::engines::Engines;
use crate::engines::comfyui::handler::{
    Keep, Left, PromptArgs, PromptFailure, PromptRun, cancel_prompt, remove_outputs, run_prompt,
};
use crate::jobs::record::{self, JobRow};
use crate::jobs::{
    EngineKind, EstimateKey, JOB_CANCELLED, JobCompletion, JobCtx, JobDone, JobFailure, JobFuture,
    JobHandler, JobId, JobSpec, Lane, Priority, cancelled_error,
};
use crate::tools::CallCtx;
use crate::tools::asset_tools::Asset;

/// The profile as it was when the call was accepted.
#[derive(Serialize, Deserialize)]
pub(super) struct ProfileArgs {
    pub(super) id: String,
    /// [`profile_hash`](super::profile_hash) of `data`.
    pub(super) hash: String,
    pub(super) data: Value,
}

impl ProfileArgs {
    pub(super) fn parse(&self, job: &JobCtx) -> Result<ModelProfile, JobFailure> {
        ModelProfile::parse(&self.data).map_err(|_| {
            let why = "The model profile of a picture job can't be read.";
            JobFailure::Final(bug(why, job))
        })
    }
}

/// Submits a job of `kind` that draws into `asset`; its id. `args` are the job's, and hold no more
/// than its handler may read.
///
/// # Errors
/// The queue's.
pub(super) async fn submit(
    ctx: &CallCtx,
    kind: &'static str,
    asset: &Asset,
    args: &impl Serialize,
    expected_secs: u32,
    expected_output_bytes: u64,
) -> Result<String, ErrorBody> {
    let spec = JobSpec {
        kind,
        lane: Lane::GpuHeavy,
        priority: Priority::for_caller(&ctx.session.caller, false),
        module: IMAGE_MODULE.to_string(),
        args: serde_json::to_value(args).expect("the job's arguments serialise"),
        project: Some(asset.project.clone()),
        asset_id: Some(asset.asset_id.clone()),
        doc_id: None,
        expected_secs,
        expected_output_bytes,
        vram_need_mib: None,
        engine: Some(EngineKind::ComfyUi),
        group: None,
        external_side_effects: false,
    };
    Ok(ctx.jobs.submit(&ctx.job_caller(), spec).await?.job_id)
}

/// The job of `kind` that holds the call's idempotency key: this very call submitted it, and the core
/// died before it could store the answer (CORE-016). A tool that leaves something to chance takes
/// that from the job, so the call asks for the same one; [`submit`] says whether it does.
///
/// # Errors
/// `state.unavailable`.
pub(super) async fn earlier(ctx: &CallCtx, kind: &str) -> Result<Option<JobRow>, ErrorBody> {
    let caller = ctx.job_caller();
    let Some(key) = &caller.idem_key else {
        return Ok(None);
    };
    let state = &ctx.workspace()?.state;
    let row = record::of_key(state, &caller.idem_scope, key).await;
    let row = row.map_err(|e| {
        let trace_id = &ctx.trace_id;
        tracing::error!(answered = true, trace_id, error = %e, "the job of a call's key can't be read");
        let why = "The core's state database is not available; retry with the same idempotency key.";
        ErrorBody::new(&codes::STATE_UNAVAILABLE, why, trace_id)
    })?;
    Ok(row.filter(|row| row.kind == kind))
}

/// Draws the pictures of one job: its arguments, its graph, and what is recorded of them.
pub(super) type Draw =
    for<'a> fn(&'a PictureHandler, &'a JobCtx) -> JobFuture<'a, Result<JobDone, JobFailure>>;

/// Runs the picture jobs of one kind, and tidies up after those that end between two attempts
/// (module docs).
#[derive(Debug)]
pub struct PictureHandler {
    kind: &'static str,
    /// Of the job's arguments.
    estimate_key: fn(&Value) -> Option<EstimateKey>,
    draw: Draw,
    engines: Weak<Engines>,
    /// The jobs whose attempts so far left files in ComfyUI's folder that nobody wants, should the
    /// job end without another attempt.
    unwanted: Mutex<HashSet<JobId>>,
}

impl PictureHandler {
    pub(super) fn new(
        kind: &'static str,
        estimate_key: fn(&Value) -> Option<EstimateKey>,
        draw: Draw,
        engines: Weak<Engines>,
    ) -> PictureHandler {
        PictureHandler {
            kind,
            estimate_key,
            draw,
            engines,
            unwanted: Mutex::default(),
        }
    }

    pub(super) fn engines(&self, job: &JobCtx) -> Result<Arc<Engines>, JobFailure> {
        let engines = self.engines.upgrade();
        engines.ok_or_else(|| JobFailure::Final(bug("The engines are gone.", job)))
    }

    /// [`check`], which a cancel ends at once: not even for the answer of a silent ComfyUI does a
    /// cancelled job wait here, since nothing was sent yet.
    pub(super) async fn files(
        &self,
        job: &JobCtx,
        engines: &Arc<Engines>,
        files: &[ProfileFile],
        add_ons: &[AddOn],
    ) -> Result<Installed, JobFailure> {
        let mut cancel = job.cancel.clone();
        tokio::select! {
            files = check(job, engines, files, add_ons) => files,
            Ok(_) = cancel.wait_for(|cancelled| *cancelled) => {
                Err(JobFailure::Final(cancelled_error(&job.trace_id)))
            }
        }
    }

    fn unwanted(&self) -> MutexGuard<'_, HashSet<JobId>> {
        self.unwanted.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One attempt at the prompt of `args`, noting what it leaves behind. While it runs nothing is
    /// noted, so nothing is removed if it never returns.
    pub(super) async fn attempt(
        &self,
        job: &JobCtx,
        args: PromptArgs,
    ) -> Result<PromptRun, JobFailure> {
        let before = self.unwanted().remove(&job.id);
        let result = run_prompt(&self.engines, job, args, Keep::WhatWasMade).await;
        result.map_err(|PromptFailure { failure, left }| {
            if left == Left::Unwanted || (before && left == Left::AsBefore) {
                self.unwanted().insert(job.id.clone());
            }
            failure
        })
    }
}

impl JobHandler for PictureHandler {
    fn kind(&self) -> &'static str {
        self.kind
    }

    fn estimate_key(&self, args: &Value) -> Option<String> {
        (self.estimate_key)(args).map(|key| key.key)
    }

    fn run<'a>(&'a self, job: &'a JobCtx) -> JobFuture<'a, Result<JobDone, JobFailure>> {
        (self.draw)(self, job)
    }

    fn cancel_in_engine<'a>(&'a self, job: &'a JobCtx) -> JobFuture<'a, ()> {
        Box::pin(cancel_prompt(&self.engines, job))
    }
}

impl JobCompletion for PictureHandler {
    fn completed<'a>(
        &'a self,
        job: &'a JobCtx,
        outcome: &'a Outcome<ToolOutput>,
        _done: Option<&'a JobDone>,
    ) -> JobFuture<'a, ()> {
        Box::pin(async move {
            let unwanted = self.unwanted().remove(&job.id);
            // A job that worked has tidied up itself. One that a stop of the core ends keeps all.
            let ended = matches!(outcome, Outcome::Error { error }
                if error.code != codes::CORE_DRAINING.code);
            if unwanted && ended {
                remove_outputs(&self.engines, &job.id).await;
            }
        })
    }
}

/// The arguments [`submit`] gave the job.
pub(super) fn args_of<T: DeserializeOwned>(job: &JobCtx) -> Result<T, JobFailure> {
    serde_json::from_value(job.spec.args.clone()).map_err(|_| {
        let why = "The arguments of a picture job can't be read.";
        JobFailure::Final(bug(why, job))
    })
}

/// The job's result and the run it records, of what `run` left. `said` are the warnings the job
/// itself has for its result.
pub(super) async fn done(
    job: &JobCtx,
    engines: &Engines,
    drawn: Drawn<'_>,
    run: PromptRun,
    said: Vec<String>,
) -> Result<JobDone, JobFailure> {
    let requested = drawn.seeds.len();
    let round = round(job, engines, drawn, run.files)
        .await
        .map_err(JobFailure::Final)?;
    let made = round.paths.len();
    let stopped = run.stopped.map(|failure| match failure {
        JobFailure::Final(error)
        | JobFailure::Retryable(error)
        | JobFailure::Unknown(error)
        | JobFailure::Interrupted { error, .. } => error,
    });
    // A cancel that came once every picture was made changes nothing.
    let stopped = stopped.filter(|e| e.code != JOB_CANCELLED || made < requested);
    let of_prompt = &run.done.structured["warnings"];
    let mut warnings: Vec<String> = of_prompt
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| w.as_str().map(String::from))
        .chain(said)
        .collect();
    if stopped.is_none() && made < requested {
        warnings.push(format!(
            "ComfyUI said it was done and gave {made} of {requested} pictures."
        ));
    }
    let mut structured = json!({
        "run_id": round.run_id,
        "ref": round.first_ref,
        "files": round.paths,
        "requested": requested,
        "made": made,
    });
    if let Some(error) = &stopped {
        structured["stopped"] = if error.code == JOB_CANCELLED {
            json!({"why": "cancelled"})
        } else {
            json!({"why": "failed", "error": error})
        };
    }
    if !warnings.is_empty() {
        structured["warnings"] = json!(warnings);
    }
    Ok(JobDone {
        structured,
        // The staged files are moved when the run is recorded. Nothing else of the prompt's own
        // result goes on: it holds the graph, and so the texts.
        artifacts: Vec::new(),
        record: Some(round.plan),
        windows: run.done.windows,
        stopped: stopped.map(Box::new),
        folders: round.folders,
    })
}

/// `error` with the job's trace id.
pub(super) fn traced(job: &JobCtx, mut error: ErrorBody) -> ErrorBody {
    error.trace_id.clone_from(&job.trace_id);
    error
}

fn bug(what: &str, job: &JobCtx) -> ErrorBody {
    ErrorBody::new(
        &codes::CORE_BUG,
        format!("{what} This is a bug in LILITH."),
        job.trace_id.clone(),
    )
}
