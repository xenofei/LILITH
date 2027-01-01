//! `image.generate` (Appendix H "Picture tools"; CORE-144, IMG-142, PFP-R1, PFP-R14): checks a
//! request, fixes all that is left to chance, and submits one job for it.
//!
//! What a call can know without the engine it refuses here, before there is a job. Seeds and the
//! name of a new asset are drawn here, so a job that runs again draws the same pictures into the
//! same asset. A call that comes again after a core died without answering it takes them from the
//! job it submitted then ([`earlier`]). The core never judges a prompt.
//!
//! [`job`] is the job, and `args` what it is given.

pub(super) mod args;
pub mod job;

use std::sync::Arc;

use lil_protocol::{EffectClass, ErrorBody};
use lil_schema::model_profile::SizeRules;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use self::args::{GENERATE_KIND, PictureArgs, estimate_key};
use super::IMAGE_MODULE;
use super::adapters::MAX_PICTURES;
use super::asset::existing;
use super::files::{State, missing_error, state};
use super::job::{Asker, ProfileArgs, earlier, submit};
use super::profiles::{Chosen, choose};
use super::size::nearest_side;
use crate::engines::comfyui::handler::DEFAULT_EXPECTED_SECS;
use crate::engines::tools::{EnginesSlot, engines_of};
use crate::jobs::EstimateKey;
use crate::jobs::record::JobRow;
use crate::resources::Resources;
use crate::tools::asset_tools::{Asset, asset_of, invalid};
use crate::tools::{CallCtx, Registry, typed_tool, with_estimate_key};

/// The largest seed: what a JavaScript number, and so the app's panel, holds exactly.
pub(super) const MAX_SEED: u64 = (1 << 53) - 1;
/// The watchdog's yardstick for each picture after the first.
const SECS_EACH: u32 = 60;

const GENERATE_DESCRIPTION: &str = "Makes 1 to 8 pictures of one prompt on this PC (batch_count, \
    default 1), with a model profile of image.profiles, and records them as one candidate run of \
    an asset of the type image: a new asset, or with asset_id a new round of that one. Returns at \
    once with job_id; job.wait gives the result: run_id, ref (the first picture), files, requested \
    and made. The prompt is sent as it is written: no content rules apply. width and height must \
    fit the profile's sizes; a size that doesn't is refused with the nearest one that does. \
    seed_mode random (the default) draws a seed for each picture, fixed counts up from seed; seeds \
    lists them. negative names what to avoid, and counts only for a profile with uses_negative. \
    Without profile the project's default one is used. A cancelled job keeps the pictures it has \
    made.";

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GenerateArgs {
    /// What the picture shows.
    prompt: String,
    /// What it should not show.
    negative: Option<String>,
    width: u32,
    height: u32,
    /// `random` without it.
    seed_mode: Option<SeedMode>,
    /// The first picture's seed; only with `fixed`, and at most 9007199254740991.
    seed: Option<u64>,
    /// How many pictures, 1 to 8.
    batch_count: Option<u32>,
    /// The id of a model profile.
    profile: Option<String>,
    project: Option<String>,
    /// An asset of the type `image`, for a new round of it.
    asset_id: Option<String>,
    #[expect(
        dead_code,
        reason = "there is one destination, and any other is refused"
    )]
    destination: Option<Destination>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum SeedMode {
    Random,
    Fixed,
}

/// Where the pictures go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Destination {
    Asset,
}

/// `image.generate`'s result.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GenerateResult {
    job_id: String,
    project: String,
    asset_id: String,
    /// The id of the profile used.
    profile: String,
    /// One for each picture.
    seeds: Vec<u64>,
}

async fn generate(
    ctx: &CallCtx,
    resources: &Resources,
    engines: &EnginesSlot,
    args: GenerateArgs,
) -> Result<(GenerateResult, String), ErrorBody> {
    let earlier = earlier(ctx, GENERATE_KIND).await?;
    let asset = match &args.asset_id {
        Some(id) => {
            let or = "leave asset_id out to make a new asset";
            existing(ctx, args.project.clone(), id, or).await?.0
        }
        None => new_asset(ctx, args.project.clone(), earlier.as_ref()).await?,
    };
    if args.prompt.trim().is_empty() {
        return Err(invalid(ctx, "Write what the picture should show.".into()));
    }
    let count = args.batch_count.unwrap_or(1);
    if !(1..=MAX_PICTURES).contains(&count) {
        return Err(invalid(
            ctx,
            format!("batch_count is {count}, and a request makes 1 to {MAX_PICTURES} pictures."),
        ));
    }
    let Chosen {
        id: profile,
        hash,
        data,
        profile: model,
        ..
    } = choose(ctx, resources, args.profile.as_deref()).await?;
    fits(&profile, &model.size, args.width, args.height).map_err(|why| invalid(ctx, why))?;
    let mode = args.seed_mode.unwrap_or(SeedMode::Random);
    let seeds = seeds(ctx, mode, args.seed, count, earlier.as_ref())?;
    let engines = engines_of(engines, ctx)?;
    // What isn't known for certain goes on: the job asks the engine itself.
    if let State::Missing(files) = state(&engines, &model.files, &model.add_ons).await {
        return Err(missing_error(&files, &ctx.trace_id));
    }

    let file_names = model.files.iter().map(|f| f.name.clone());
    let add_on_names = model.add_ons.iter().map(|a| a.name.clone());
    let job = PictureArgs {
        models: file_names.chain(add_on_names).collect(),
        profile: ProfileArgs {
            id: profile.clone(),
            hash,
            data,
        },
        prompt: args.prompt,
        negative: args.negative.unwrap_or_default(),
        width: args.width,
        height: args.height,
        seeds: seeds.clone(),
        random: mode == SeedMode::Random,
        asset: format!("{}/{}", asset.project, asset.asset_id),
        new_asset: args.asset_id.is_none(),
        asker: Asker::of(ctx),
    };
    let secs = DEFAULT_EXPECTED_SECS + SECS_EACH * (count - 1);
    let bytes = most_bytes(args.width, args.height, count);
    let job_id = submit(ctx, GENERATE_KIND, &asset, &job, secs, bytes).await?;
    let Asset {
        project, asset_id, ..
    } = asset;
    let summary = format!("making {count} picture(s) in {asset_id}: job {job_id}");
    Ok((
        GenerateResult {
            job_id,
            project,
            asset_id,
            profile,
            seeds,
        },
        summary,
    ))
}

/// The asset that a call without one makes: that of its `earlier` job, or a [`fresh`] one.
///
/// # Errors
/// [`asset_of`]'s.
async fn new_asset(
    ctx: &CallCtx,
    project: Option<String>,
    earlier: Option<&JobRow>,
) -> Result<Asset, ErrorBody> {
    match earlier.and_then(|job| job.project.as_ref().zip(job.asset_id.as_ref())) {
        Some((its, name)) => asset_of(ctx, project.or_else(|| Some(its.clone())), name).await,
        None => fresh(ctx, project).await,
    }
}

/// A new asset's name, `img_<yyyymmdd>_<hhmm>_<xxxx>`: the moment in UTC and four hex digits,
/// never a word of the prompt. Its folder is made when its first run is recorded.
///
/// # Errors
/// [`asset_of`]'s.
async fn fresh(ctx: &CallCtx, project: Option<String>) -> Result<Asset, ErrorBody> {
    loop {
        let store = &ctx.workspace()?.store;
        let moment = lil_schema::time::run_id(store.now_utc());
        let moment = moment.trim_start_matches("r_");
        let id = store.ids().id("img");
        let name = format!("img_{moment}_{}", &id[id.len() - 4..]);
        let asset = asset_of(ctx, project.clone(), &name).await?;
        let manifest = asset.manifest.abs(store.root());
        let taken = manifest.parent().is_some_and(std::path::Path::exists);
        if !taken {
            return Ok(asset);
        }
    }
}

/// Whether the model takes the size.
///
/// # Errors
/// The sentence that says why not, with the nearest size it takes.
pub(super) fn fits(
    profile: &str,
    rules: &SizeRules,
    width: u32,
    height: u32,
) -> Result<(), String> {
    let nearest = nearest_side(width, rules).zip(nearest_side(height, rules));
    if nearest == Some((width, height)) {
        return Ok(());
    }
    let nearest = nearest.map_or_else(
        || "No size is one, so the profile has to be corrected.".to_string(),
        |(w, h)| format!("The nearest size that works is {w} x {h}."),
    );
    Err(format!(
        "{width} x {height} is no size for the model profile `{profile}`: each side has to be a \
         multiple of {} from {} to {}. {nearest}",
        rules.multiple, rules.min_side, rules.max_side
    ))
}

/// The seeds of `count` pictures. Those of the call's `earlier` job, when it draws as many, stand
/// for new random ones.
fn seeds(
    ctx: &CallCtx,
    mode: SeedMode,
    seed: Option<u64>,
    count: u32,
    earlier: Option<&JobRow>,
) -> Result<Vec<u64>, ErrorBody> {
    let refuse = |why: String| Err(invalid(ctx, why));
    match (mode, seed) {
        (SeedMode::Random, None) => {
            let job = earlier.and_then(|job| PictureArgs::deserialize(&job.args).ok());
            if let Some(job) = job.filter(|job| job.seeds.len() == count as usize) {
                return Ok(job.seeds);
            }
            let ids = ctx.workspace()?.store.ids().clone();
            Ok((0..count).map(|_| random_seed(&ids.id("seed"))).collect())
        }
        (SeedMode::Random, Some(_)) => refuse(
            "A seed counts only with seed_mode `fixed`. Say so, or leave the seed out.".into(),
        ),
        (SeedMode::Fixed, None) => refuse("seed_mode `fixed` needs a seed.".into()),
        (SeedMode::Fixed, Some(first)) => {
            let more = u64::from(count - 1);
            if first > MAX_SEED - more {
                return refuse(format!(
                    "The seed {first} is too large: with {count} picture(s) it is at most {}.",
                    MAX_SEED - more
                ));
            }
            Ok((first..=first + more).collect())
        }
    }
}

/// A seed from the random part of an id of the core's own source.
fn random_seed(id: &str) -> u64 {
    let digits = id.rsplit('_').next().unwrap_or_default();
    u64::from_str_radix(digits, 16).unwrap_or_default() & MAX_SEED
}

/// More than the pictures' files can take: four bytes for each point.
pub(super) fn most_bytes(width: u32, height: u32, count: u32) -> u64 {
    (u64::from(width) * u64::from(height))
        .saturating_mul(4)
        .saturating_mul(u64::from(count))
}

/// The key of the job a call would submit; none when it names no profile, since the settings say
/// which one that is.
fn call_estimate_key(args: &Value) -> Option<EstimateKey> {
    let side = |key: &str| args.get(key).and_then(Value::as_u64);
    let count = side("batch_count").unwrap_or(1);
    let profile = args.get("profile")?.as_str()?;
    Some(estimate_key(
        profile,
        side("width")?,
        side("height")?,
        count,
    ))
}

/// Registers `image.generate` on `reg`.
pub(super) fn register(reg: &mut Registry, resources: &Arc<Resources>, engines: &EnginesSlot) {
    let (resources, engines) = (resources.clone(), engines.clone());
    let tool = typed_tool(
        GENERATE_KIND,
        GENERATE_DESCRIPTION,
        EffectClass::Write,
        IMAGE_MODULE,
        move |ctx, args: GenerateArgs| {
            let (resources, engines) = (resources.clone(), engines.clone());
            Box::pin(async move { generate(ctx, &resources, &engines, args).await })
        },
    );
    reg.register(with_estimate_key(tool, call_estimate_key));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The free space asked for before a job starts is enough for pictures that can't be
    /// compressed, however many and large they are.
    #[test] // spec: CORE-128
    fn the_space_asked_for_holds_every_picture() {
        for (width, height, count) in [(1, 1, 1), (512, 768, 3), (4096, 4096, MAX_PICTURES)] {
            let points = u64::from(width) * u64::from(height);
            let bytes = most_bytes(width, height, count);
            assert!(bytes >= points * 4 * u64::from(count), "{bytes}");
        }
        let largest = most_bytes(u32::MAX, u32::MAX, MAX_PICTURES);
        assert!(largest >= most_bytes(u32::MAX, u32::MAX, 1), "{largest}");
    }
}
