//! The graph of the Qwen-Image 2.1 models (PFP-R21): the one that drew the compared pictures, with a
//! branch for each picture. It has the model's own text node, its own schedule as numbers and one
//! guider for all pictures, and uses only node classes that ComfyUI brings itself. There is no
//! finish (PFP-R22).

use lil_protocol::ErrorBody;
use lil_schema::model_profile::{FileRole, ModelProfile};
use serde_json::{Value, json};

use super::graph::{Graph, TEXT_ENCODER, output_of};
use super::{Draft, IDS_EACH, bug, draft_texts};
use crate::image::Installed;

/// Goes up with each change to the graph, so a recipe says which graph drew its pictures.
pub const QWEN_IMAGE_2_1_VERSION: u32 = 1;

// The shared nodes beside the loaders.
const TEXTS: u32 = 4;
const SCHEDULE: u32 = 5;
const SAMPLER: u32 = 6;
const GUIDER: u32 = 7;

/// As [`super::draft_graph`], which has looked at the adapter and the seeds.
pub(super) fn draft_graph(
    p: &ModelProfile,
    files: &Installed,
    d: &Draft<'_>,
) -> Result<Value, ErrorBody> {
    // `ModelProfile::parse` lets no such profile through.
    let Some(sigmas) = &p.draft.sigmas else {
        return Err(bug("The model profile has no schedule of its own."));
    };
    let mut graph = Graph::default();
    graph.loaders(files, FileRole::Model, "qwen_image")?;
    let texts = draft_texts(&p.draft, d.prompt, d.negative);
    graph.node(
        TEXTS,
        "TextEncodeQwenImage21",
        json!({
            "clip": output_of(TEXT_ENCODER),
            "prompt": texts.prompt,
            "negative_prompt": texts.negative,
            // It sizes reference pictures only, and there are none.
            "resolution": 1024,
        }),
    );
    // Rust writes no exponent, which the node would read as two numbers.
    let sigmas: Vec<String> = sigmas.iter().map(f64::to_string).collect();
    graph.node(
        SCHEDULE,
        "ManualSigmas",
        json!({"sigmas": sigmas.join(", ")}),
    );
    graph.node(
        SAMPLER,
        "KSamplerSelect",
        json!({"sampler_name": p.draft.sampler}),
    );
    let model = graph.add_ons(files)?;
    graph.node(
        GUIDER,
        "CFGGuider",
        json!({
            "model": output_of(model),
            "positive": output_of(TEXTS),
            // The text node's second output.
            "negative": [TEXTS.to_string(), 1],
            "cfg": p.draft.cfg,
        }),
    );
    for (picture, seed) in (1..).zip(d.seeds) {
        let latent = picture * IDS_EACH;
        let (sampled, noise) = (latent + 1, latent + 4);
        graph.empty_latent(latent, d);
        graph.node(
            sampled,
            "SamplerCustomAdvanced",
            json!({
                "noise": output_of(noise),
                "guider": output_of(GUIDER),
                "sampler": output_of(SAMPLER),
                "sigmas": output_of(SCHEDULE),
                "latent_image": output_of(latent),
            }),
        );
        graph.saved(sampled);
        graph.node(noise, "RandomNoise", json!({"noise_seed": seed}));
    }
    Ok(graph.done())
}
