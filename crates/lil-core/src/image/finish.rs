//! `image.finish` (Appendix H "Picture tools", "Finish"; IMG-187, PFP-R13): makes a larger, better
//! picture of a take of `image.generate`, as a new run of its asset. The take stays as it is.
//!
//! [`take`] finds the picture and what is known of its making; this file checks the profile it was
//! drawn with and submits the [`job`].

pub mod job;
mod take;

use std::sync::Arc;

use lil_protocol::{EffectClass, ErrorBody};
use lil_schema::model_profile::ModelProfile;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use self::job::{FinishJob, estimate_key};
use self::take::{Take, take};
use super::files::{State, missing_error, state};
use super::generate::{fits, most_bytes};
use super::job::{Asker, ProfileArgs, submit};
use super::profiles::{Chosen, choose};
use super::size::finished_size;
use super::{IMAGE_MODULE, finish_files};
use crate::engines::comfyui::handler::DEFAULT_EXPECTED_SECS;
use crate::engines::tools::{EnginesSlot, engines_of};
use crate::resources::Resources;
use crate::tools::asset_tools::invalid;
use crate::tools::{CallCtx, Registry, typed_tool, with_estimate_key};

/// The job kind, the tool's name.
pub(super) const FINISH_KIND: &str = "image.finish";

/// What a finish takes longer than one quick picture, for the watchdog's yardstick. That allows 60
/// seconds for a picture of eight steps. Twelve steps are one and a half times as many, each on
/// 2.25 times the points (one and a half times the length and the width) and calculated twice, since
/// the negative text counts: 6.75 times 60 seconds, and a minute for the upscaler.
const SECS_MORE: u32 = 465;

const FINISH_DESCRIPTION: &str = "Makes a larger, better picture of one take of image.generate: \
    an upscaler enlarges it, and the finish model of its model profile draws over it with the same \
    prompt and seed. ref is the take's candidate ref, as asset.get or image.generate's result gives \
    it. The result is a new candidate run of the same asset; the take stays as it is. Returns at \
    once with job_id; job.wait gives the result: run_id, ref, files, requested and made. A picture \
    that is finished already, or that image.generate didn't make, is refused; so is one whose file \
    was changed. image.profiles says in finish whether the files this needs are there.";

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FinishArgs {
    /// The take's candidate ref, `lil://<ws>/<project>/<asset>@candidate/<run>/<file>`.
    r#ref: String,
}

/// `image.finish`'s result.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FinishResult {
    job_id: String,
    project: String,
    asset_id: String,
    /// The id of the profile used.
    profile: String,
}

async fn finish(
    ctx: &CallCtx,
    resources: &Resources,
    engines: &EnginesSlot,
    args: FinishArgs,
) -> Result<(FinishResult, String), ErrorBody> {
    let Take {
        asset,
        draft,
        seed,
        made,
    } = take(ctx, &args.r#ref).await?;
    let Chosen {
        id: profile,
        hash,
        data,
        profile: model,
        ..
    } = choose(ctx, resources, Some(&made.profile.id)).await?;
    let (Some(finish), Some(files)) = (&model.finish, finish_files(&model)) else {
        return Err(invalid(
            ctx,
            format!(
                "The model profile `{profile}` doesn't say how a picture is finished. Add a \
                 finish to it, or pick a picture of another profile."
            ),
        ));
    };
    // Its recipe is a file that anybody may have written.
    if fits(&profile, &model.size, made.width, made.height).is_err() {
        return Err(invalid(
            ctx,
            format!(
                "The picture's recipe says it is {} x {}, which is no size of the model profile \
                 `{profile}`. Make a picture of a size it takes, and finish that.",
                made.width, made.height
            ),
        ));
    }
    let engines = engines_of(engines, ctx)?;
    // What isn't known for certain goes on: the job asks the engine itself.
    if let State::Missing(files) = state(&engines, &files, &model.add_ons).await {
        return Err(missing_error(&files, &ctx.trace_id));
    }

    let (width, height) = finished_size(made.width, made.height, finish.scale, &model.size);
    let job = FinishJob {
        models: names(&model),
        other_profile: made.profile.hash != hash,
        profile: ProfileArgs {
            id: profile.clone(),
            hash,
            data,
        },
        draft,
        width,
        height,
        seed,
        asker: Asker::of(ctx),
    };
    let secs = DEFAULT_EXPECTED_SECS + SECS_MORE;
    let bytes = most_bytes(width, height, 1);
    let job_id = submit(ctx, FINISH_KIND, &asset, &job, secs, bytes).await?;
    let summary = format!("finishing a picture of {}: job {job_id}", asset.asset_id);
    Ok((
        FinishResult {
            job_id,
            project: asset.project,
            asset_id: asset.asset_id,
            profile,
        },
        summary,
    ))
}

/// The names of the files a finish with `model` loads, for the job's environment record (CORE-130).
fn names(model: &ModelProfile) -> Vec<String> {
    let files = finish_files(model).into_iter().flatten().map(|f| f.name);
    let add_ons = model.add_ons.iter().map(|a| a.name.clone());
    files.chain(add_ons).collect()
}

/// Registers `image.finish` on `reg`.
pub(super) fn register(reg: &mut Registry, resources: &Arc<Resources>, engines: &EnginesSlot) {
    let (resources, engines) = (resources.clone(), engines.clone());
    let tool = typed_tool(
        FINISH_KIND,
        FINISH_DESCRIPTION,
        EffectClass::Write,
        IMAGE_MODULE,
        move |ctx, args: FinishArgs| {
            let (resources, engines) = (resources.clone(), engines.clone());
            Box::pin(async move { finish(ctx, &resources, &engines, args).await })
        },
    );
    reg.register(with_estimate_key(tool, estimate_key));
}
