//! The job of `image.generate` (Appendix H "Picture jobs"; PFP-R1 to PFP-R6, CORE-023): it makes
//! sure of the model files, sends one graph with a branch for each picture, and has what came back
//! recorded as one candidate run ([`round`]).
//!
//! A prompt that was stopped after its first picture leaves a job that is done with what it has
//! ([`Keep::WhatWasMade`]), and says so in its result and in [`JobDone::stopped`].

use std::sync::Weak;

use lil_protocol::{ErrorBody, codes};
use lil_schema::model_profile::ModelProfile;
use serde_json::{Value, json};

use super::args::{GENERATE_KIND, PictureArgs, estimate_key};
use super::round::{Drawn, round};
use crate::engines::Engines;
use crate::engines::comfyui::handler::{Keep, PromptArgs, PromptRun, cancel_prompt, run_prompt};
use crate::image::adapters::{draft_graph, uses_negative};
use crate::image::check;
use crate::jobs::{JOB_CANCELLED, JobCtx, JobDone, JobFailure, JobFuture, JobHandler};

/// Runs `image.generate` jobs (module docs).
#[derive(Debug)]
pub struct GenerateHandler {
    engines: Weak<Engines>,
}

impl GenerateHandler {
    pub fn new(engines: Weak<Engines>) -> GenerateHandler {
        GenerateHandler { engines }
    }

    async fn draw(&self, job: &JobCtx) -> Result<JobDone, JobFailure> {
        let request: PictureArgs = serde_json::from_value(job.spec.args.clone())
            .map_err(|_| bug("The arguments of a picture job can't be read.", job))?;
        let profile = ModelProfile::parse(&request.profile.data)
            .map_err(|_| bug("The model profile of a picture job can't be read.", job))?;
        let engines = self
            .engines
            .upgrade()
            .ok_or_else(|| bug("The engines are gone.", job))?;
        let files = check(job, &engines, &profile.files, &profile.add_ons).await?;
        let graph = draft_graph(&profile, &files, &request.draft()).map_err(|mut e| {
            e.trace_id.clone_from(&job.trace_id);
            JobFailure::Final(e)
        })?;
        let args = PromptArgs {
            graph,
            preview_method: None,
            inputs: Vec::new(),
        };
        let run = run_prompt(&self.engines, job, args, Keep::WhatWasMade).await?;
        let drawn = Drawn {
            request: &request,
            profile: &profile,
            files: &files,
        };
        done(job, &engines, drawn, run).await
    }
}

impl JobHandler for GenerateHandler {
    fn kind(&self) -> &'static str {
        GENERATE_KIND
    }

    fn estimate_key(&self, args: &Value) -> Option<String> {
        let side = |key: &str| args.get(key).and_then(Value::as_u64);
        let count = args.get("seeds").and_then(Value::as_array)?.len() as u64;
        let profile = args["profile"]["id"].as_str()?;
        Some(estimate_key(profile, side("width")?, side("height")?, count).key)
    }

    fn run<'a>(&'a self, job: &'a JobCtx) -> JobFuture<'a, Result<JobDone, JobFailure>> {
        Box::pin(self.draw(job))
    }

    fn cancel_in_engine<'a>(&'a self, job: &'a JobCtx) -> JobFuture<'a, ()> {
        Box::pin(cancel_prompt(&self.engines, job))
    }
}

/// The job's result and the run it records, of what `run` left.
async fn done(
    job: &JobCtx,
    engines: &Engines,
    drawn: Drawn<'_>,
    run: PromptRun,
) -> Result<JobDone, JobFailure> {
    let (request, profile) = (drawn.request, drawn.profile);
    let round = round(job, engines, drawn, run.files)
        .await
        .map_err(JobFailure::Final)?;
    let (requested, made) = (request.seeds.len(), round.paths.len());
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
        .collect();
    if !uses_negative(&profile.draft) && !request.negative.trim().is_empty() {
        warnings.push(format!(
            "The negative prompt was not used: the model profile `{}` draws at a CFG of 1 or \
             less, where it changes nothing.",
            request.profile.id
        ));
    }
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
    })
}

fn bug(what: &str, job: &JobCtx) -> JobFailure {
    JobFailure::Final(ErrorBody::new(
        &codes::CORE_BUG,
        format!("{what} This is a bug in LILITH."),
        job.trace_id.clone(),
    ))
}
