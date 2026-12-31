//! `image.generate` (Appendix H "Picture tools"; CORE-144, IMG-142, PFP-R1, PFP-R14): checks a
//! request, fixes all that is left to chance, and submits one job for it.
//!
//! What a call can know without the engine it refuses here, before there is a job. Seeds and the
//! name of a new asset are drawn here, so a job that runs again draws the same pictures into the
//! same asset. The core never judges a prompt.
//!
//! [`job`] is the job, `args` what it is given, and `round` the run it records.

pub(super) mod args;
pub mod job;
mod round;

use std::sync::Arc;

use lil_protocol::{EffectClass, ErrorBody, codes};
use lil_schema::Status;
use lil_schema::model_profile::SizeRules;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use self::args::{GENERATE_KIND, PictureArgs, ProfileArgs, estimate_key};
pub use self::job::GenerateHandler;
use super::adapters::MAX_PICTURES;
use super::files::{State, missing_error, state};
use super::profiles::{Chosen, choose};
use super::size::nearest_side;
use super::{IMAGE_ASSET, IMAGE_MODULE};
use crate::engines::comfyui::handler::DEFAULT_EXPECTED_SECS;
use crate::engines::tools::{EnginesSlot, engines_of};
use crate::jobs::{EngineKind, EstimateKey, JobSpec, Lane, Priority};
use crate::pipeline::candidate::damaged;
use crate::pipeline::{actor_of, status_by};
use crate::resources::Resources;
use crate::store::StoreError;
use crate::tools::asset_tools::{Asset, asset_of, invalid, read_manifest, unknown_asset};
use crate::tools::{CallCtx, Registry, typed_tool, with_estimate_key};

/// The largest seed: what a JavaScript number, and so the app's panel, holds exactly.
const MAX_SEED: u64 = (1 << 53) - 1;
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
    let asset = match &args.asset_id {
        Some(id) => existing(ctx, args.project.clone(), id).await?,
        None => fresh(ctx, args.project.clone()).await?,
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
    let seeds = seeds(ctx, args.seed_mode, args.seed, count)?;
    let engines = engines_of(engines, ctx)?;
    // What isn't known for certain goes on: the job asks the engine itself.
    if let State::Missing(files) = state(&engines, &model.files, &model.add_ons).await {
        return Err(missing_error(&files, &ctx.trace_id));
    }

    let caller = &ctx.session.caller;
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
        new_asset: args.asset_id.is_none(),
        by: status_by(caller).as_str().to_string(),
        actor: actor_of(caller).to_value(),
    };
    let Asset {
        project, asset_id, ..
    } = asset;
    let spec = JobSpec {
        kind: GENERATE_KIND,
        lane: Lane::GpuHeavy,
        priority: Priority::for_caller(caller, false),
        module: IMAGE_MODULE.to_string(),
        args: serde_json::to_value(job).expect("the job's arguments serialise"),
        project: Some(project.clone()),
        asset_id: Some(asset_id.clone()),
        doc_id: None,
        expected_secs: DEFAULT_EXPECTED_SECS + SECS_EACH * (count - 1),
        expected_output_bytes: most_bytes(args.width, args.height, count),
        vram_need_mib: None,
        engine: Some(EngineKind::ComfyUi),
        group: None,
        external_side_effects: false,
    };
    let job_id = ctx.jobs.submit(&ctx.job_caller(), spec).await?.job_id;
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

/// The asset `asset_id`, for a new round.
///
/// # Errors
/// [`asset_of`]'s; `asset.unknown`; `manifest.needs_repair`; `params.invalid` for an asset of
/// another type; `status.invalid_transition` for one that takes no new run.
async fn existing(
    ctx: &CallCtx,
    project: Option<String>,
    asset_id: &str,
) -> Result<Asset, ErrorBody> {
    let asset = asset_of(ctx, project, asset_id).await?;
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    let manifest = read_manifest(asset.store(), &asset.manifest)
        .await
        .map_err(error)?;
    let Some(manifest) = manifest else {
        return Err(unknown_asset(ctx, &asset));
    };
    if damaged(&manifest) {
        return Err(error(StoreError::NeedsRepair(asset.manifest.clone())));
    }
    let view = manifest.view();
    let kind = view.asset_type.unwrap_or_default();
    if kind != IMAGE_ASSET {
        return Err(invalid(
            ctx,
            format!(
                "The asset `{asset_id}` is of the type `{}`, and pictures go into one of the type \
                 `{IMAGE_ASSET}`. Leave asset_id out to make a new asset.",
                lil_parse::shown_text(&kind, 80)
            ),
        ));
    }
    let undo = match view.status {
        Some(Status::Blocked) => "Unblock it",
        Some(Status::Deprecated) => "Bring it back",
        _ => return Ok(asset),
    };
    let status = view.status.map_or("", Status::as_str);
    Err(ErrorBody::new(
        &codes::STATUS_INVALID_TRANSITION,
        format!(
            "The asset `{asset_id}` is {status}, so it takes no new pictures. {undo} first, or \
             leave asset_id out to make a new asset."
        ),
        ctx.trace_id.clone(),
    ))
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
fn fits(profile: &str, rules: &SizeRules, width: u32, height: u32) -> Result<(), String> {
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

/// The seeds of `count` pictures.
fn seeds(
    ctx: &CallCtx,
    mode: Option<SeedMode>,
    seed: Option<u64>,
    count: u32,
) -> Result<Vec<u64>, ErrorBody> {
    let refuse = |why: String| Err(invalid(ctx, why));
    match (mode.unwrap_or(SeedMode::Random), seed) {
        (SeedMode::Random, None) => {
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
fn most_bytes(width: u32, height: u32, count: u32) -> u64 {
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
