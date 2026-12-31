//! What an `image.generate` job is given: all it needs, so it asks nothing again that may have
//! changed since the call.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::image::adapters::Draft;
use crate::jobs::EstimateKey;

/// The job kind, the tool's name.
pub const GENERATE_KIND: &str = "image.generate";

/// The job's arguments. No `Debug`: the texts are private.
#[derive(Serialize, Deserialize)]
pub(super) struct PictureArgs {
    pub(super) profile: ProfileArgs,
    pub(super) prompt: String,
    pub(super) negative: String,
    pub(super) width: u32,
    pub(super) height: u32,
    /// One for each picture, in the order of the graph's branches.
    pub(super) seeds: Vec<u64>,
    /// The profile's files by name, for the job's environment record (CORE-130).
    pub(super) models: Vec<String>,
    /// The asset is this request's own and has no folder until the run is recorded.
    pub(super) new_asset: bool,
    /// Who asked: `StatusBy` and `Actor` as a manifest has them.
    pub(super) by: String,
    pub(super) actor: Value,
}

/// The profile as it was when the call was accepted.
#[derive(Serialize, Deserialize)]
pub(super) struct ProfileArgs {
    pub(super) id: String,
    /// [`profile_hash`](crate::image::profile_hash) of `data`.
    pub(super) hash: String,
    pub(super) data: Value,
}

impl PictureArgs {
    pub(super) fn draft(&self) -> Draft<'_> {
        Draft {
            prompt: &self.prompt,
            negative: &self.negative,
            width: self.width,
            height: self.height,
            seeds: &self.seeds,
        }
    }
}

/// The estimate key of a request (CORE-161): what the work depends on, so neither the texts nor
/// the seeds.
pub(super) fn estimate_key(profile: &str, width: u64, height: u64, count: u64) -> EstimateKey {
    EstimateKey {
        kind: GENERATE_KIND,
        key: format!("{profile}|{width}x{height}|{count}"),
    }
}
