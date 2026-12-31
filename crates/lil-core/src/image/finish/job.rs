//! The job of `image.finish`: it sends the draft and the graph that draws over it, and records the
//! one picture as a run made from the draft. What it shares with every picture job is in
//! [`crate::image::job`].

use std::sync::Weak;

use lil_protocol::{ErrorBody, codes};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::FINISH_KIND;
use super::take::DraftFile;
use crate::engines::Engines;
use crate::engines::comfyui::handler::PromptArgs;
use crate::image::adapters::{Draft, bug, finish_graph};
use crate::image::finish_files;
use crate::image::job::{Asker, Drawn, PictureHandler, ProfileArgs, args_of, done, traced};
use crate::image::recipe::{UsedProfile, finish_recipe};
use crate::jobs::{EstimateKey, JobCtx, JobDone, JobFailure, JobFuture};
use crate::store::WsPath;

/// What the job is given: all it needs, so it asks nothing again that may have changed since the
/// call, except whether the draft is still the same. No `Debug`: the texts are private.
#[derive(Serialize, Deserialize)]
pub(super) struct FinishJob {
    pub(super) profile: ProfileArgs,
    /// The draft was drawn with another state of that profile.
    pub(super) other_profile: bool,
    pub(super) draft: DraftFile,
    /// The finished picture's.
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) seed: u64,
    /// The files by name, for the job's environment record (CORE-130).
    pub(super) models: Vec<String>,
    #[serde(flatten)]
    pub(super) asker: Asker,
}

/// Runs `image.finish` jobs.
pub fn handler(engines: Weak<Engines>) -> PictureHandler {
    PictureHandler::new(FINISH_KIND, estimate_key, draw, engines)
}

/// One key for all (CORE-161): a call holds only a ref, which says neither the profile nor the size.
#[expect(clippy::unnecessary_wraps, reason = "as every kind's")]
pub(super) fn estimate_key(_: &Value) -> Option<EstimateKey> {
    Some(EstimateKey {
        kind: FINISH_KIND,
        key: "one picture".to_string(),
    })
}

fn draw<'a>(
    pictures: &'a PictureHandler,
    job: &'a JobCtx,
) -> JobFuture<'a, Result<JobDone, JobFailure>> {
    Box::pin(async move {
        let request: FinishJob = args_of(job)?;
        let ends = |error| JobFailure::Final(traced(job, error));
        let profile = request.profile.parse(job)?;
        let engines = pictures.engines(job)?;
        let needed = finish_files(&profile).unwrap_or_default();
        let files = pictures
            .files(job, &engines, &needed, &profile.add_ons)
            .await?;
        // The request had both texts.
        let text = |key: &str| request.draft.recipe[key].as_str().unwrap_or_default();
        let seeds = [request.seed];
        let d = Draft {
            prompt: text("prompt"),
            negative: text("negative"),
            width: request.width,
            height: request.height,
            seeds: &seeds,
        };
        let (Some(open), Some(project), Some(asset_id)) =
            (&job.workspace, &job.spec.project, &job.spec.asset_id)
        else {
            return Err(ends(bug("A finish has no asset.")));
        };
        let path = &request.draft.path;
        let path = WsPath::parse(&format!("projects/{project}/assets/{asset_id}/{path}"))
            .map_err(|e| ends(e.to_error("")))?;
        let picture = path.abs(open.store.root());
        let (graph, mut inputs) = finish_graph(&profile, &files, &d, picture).map_err(ends)?;
        for input in &mut inputs {
            input.sha256 = Some(request.draft.sha256.clone());
        }
        let args = PromptArgs {
            graph,
            preview_method: None,
            inputs,
        };
        let run = pictures.attempt(job, args).await;
        let run = run.map_err(|failure| match failure {
            JobFailure::Final(e) if e.code == codes::REF_HASH_MISMATCH.code => {
                ends(draft_changed(&request.draft))
            }
            other => other,
        })?;

        let used = UsedProfile {
            id: &request.profile.id,
            hash: &request.profile.hash,
            profile: &profile,
        };
        let DraftFile {
            r#ref,
            sha256,
            recipe,
            path: from,
        } = &request.draft;
        let draft = json!({"ref": r#ref, "sha256": sha256, "recipe": recipe});
        let recipe = |seed, engine| finish_recipe(&used, &files, &d, seed, draft.clone(), engine);
        let drawn = Drawn {
            seeds: &seeds,
            new_asset: false,
            asker: &request.asker,
            made_from: Some(from),
            recipe: &recipe,
        };
        let mut said = Vec::new();
        if request.other_profile {
            said.push(format!(
                "The model profile `{}` was changed after the draft was drawn. The picture was \
                 finished with the profile as it is now.",
                request.profile.id
            ));
        }
        done(job, &engines, drawn, run, said).await
    })
}

/// What a job says whose draft isn't the one it was given any more: nothing was sent.
fn draft_changed(draft: &DraftFile) -> ErrorBody {
    let name = draft.path.rsplit('/').next().unwrap_or_default();
    ErrorBody::new(
        &codes::REF_HASH_MISMATCH,
        format!(
            "The picture `{name}` was changed or removed before it could be finished, so nothing \
             was drawn. Pick another picture."
        ),
        "",
    )
    .about(json!({"ref": draft.r#ref}))
}
