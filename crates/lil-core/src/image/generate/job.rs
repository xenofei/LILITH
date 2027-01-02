//! The job of `image.generate`: one graph with a branch for each picture, and the recipe of what it
//! drew. What it shares with every picture job is in [`crate::image::job`].

use std::sync::Weak;

use serde_json::Value;

use super::args::{GENERATE_KIND, PictureArgs, estimate_key};
use crate::engines::Engines;
use crate::engines::comfyui::handler::PromptArgs;
use crate::image::adapters::{draft_graph, uses_negative};
use crate::image::job::{Drawn, PictureHandler, args_of, done, traced};
use crate::image::recipe::{UsedProfile, draft_recipe};
use crate::jobs::{EstimateKey, JobCtx, JobDone, JobFailure, JobFuture};

/// Runs `image.generate` jobs.
pub fn handler(engines: Weak<Engines>) -> PictureHandler {
    PictureHandler::new(GENERATE_KIND, key_of, draw, engines)
}

fn key_of(args: &Value) -> Option<EstimateKey> {
    let side = |key: &str| args.get(key).and_then(Value::as_u64);
    let count = args.get("seeds").and_then(Value::as_array)?.len() as u64;
    let profile = args["profile"]["id"].as_str()?;
    Some(estimate_key(
        profile,
        side("width")?,
        side("height")?,
        count,
    ))
}

fn draw<'a>(
    pictures: &'a PictureHandler,
    job: &'a JobCtx,
) -> JobFuture<'a, Result<JobDone, JobFailure>> {
    Box::pin(async move {
        let request: PictureArgs = args_of(job)?;
        let profile = request.profile.parse(job)?;
        let engines = pictures.engines(job)?;
        let files = pictures
            .files(job, &engines, &profile.files, &profile.add_ons)
            .await?;
        let graph = draft_graph(&profile, &files, &request.draft())
            .map_err(|e| JobFailure::Final(traced(job, e)))?;
        let args = PromptArgs {
            graph,
            preview_method: None,
            inputs: Vec::new(),
        };
        let run = pictures.attempt(job, args).await?;

        let used = UsedProfile {
            id: &request.profile.id,
            hash: &request.profile.hash,
            profile: &profile,
        };
        let recipe = |seed, engine| draft_recipe(&used, &files, &request.draft(), seed, engine);
        let drawn = Drawn {
            seeds: &request.seeds,
            new_asset: request.new_asset,
            asker: &request.asker,
            made_from: None,
            recipe: &recipe,
        };
        let mut said = Vec::new();
        if !uses_negative(&profile.draft) && !request.negative.trim().is_empty() {
            said.push(format!(
                "The negative prompt was not used: the model profile `{}` draws at a CFG of 1 or \
                 less, where it changes nothing.",
                request.profile.id
            ));
        }
        done(job, &engines, drawn, run, said).await
    })
}
