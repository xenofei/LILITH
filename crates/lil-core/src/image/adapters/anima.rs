//! The graph of the Anima models: the model maker's own template in ComfyUI
//! (`image_anima_base_v1`) without its switches, with a branch for each picture. It uses only
//! node classes that ComfyUI brings itself.

use lil_protocol::{ErrorBody, codes};
use lil_schema::model_profile::{FileRole, ModelProfile};
use serde_json::{Map, Value, json};

use super::{Draft, IDS_EACH, bug, draft_texts};
use crate::image::Installed;

/// Goes up with each change to the graph, so a recipe says which graph drew its pictures.
pub const ANIMA_VERSION: u32 = 1;

// The shared nodes.
const MODEL: u32 = 1;
const TEXT_ENCODER: u32 = 2;
const VAE: u32 = 3;
const PROMPT: u32 = 4;
const NEGATIVE: u32 = 5;
const FIRST_ADD_ON: u32 = 10;
/// How many add-ons fit between the other shared nodes and the first picture's.
const MAX_ADD_ONS: usize = (IDS_EACH - FIRST_ADD_ON) as usize;

/// As [`super::draft_graph`], which has looked at the adapter and the seeds.
pub(super) fn draft_graph(
    p: &ModelProfile,
    files: &Installed,
    d: &Draft<'_>,
) -> Result<Value, ErrorBody> {
    if files.add_ons.len() > MAX_ADD_ONS {
        return Err(ErrorBody::new(
            &codes::PARAMS_INVALID,
            format!(
                "The model profile carries {} add-ons, and a picture can have at most \
                 {MAX_ADD_ONS}. Take some out of the profile.",
                files.add_ons.len()
            ),
            "",
        ));
    }
    let texts = draft_texts(p, d.prompt, d.negative);
    let mut graph = Map::new();
    let mut node = |id: u32, class: &str, inputs: Value| {
        graph.insert(
            id.to_string(),
            json!({"class_type": class, "inputs": inputs}),
        );
    };
    node(
        MODEL,
        "UNETLoader",
        json!({"unet_name": file_of(files, FileRole::Model)?, "weight_dtype": "default"}),
    );
    node(
        TEXT_ENCODER,
        "CLIPLoader",
        json!({"clip_name": file_of(files, FileRole::TextEncoder)?, "type": "stable_diffusion"}),
    );
    node(
        VAE,
        "VAELoader",
        json!({"vae_name": file_of(files, FileRole::Vae)?}),
    );
    for (id, text) in [(PROMPT, texts.prompt), (NEGATIVE, texts.negative)] {
        node(
            id,
            "CLIPTextEncode",
            json!({"text": text, "clip": output_of(TEXT_ENCODER)}),
        );
    }
    let mut model = MODEL;
    for (id, (name, strength)) in (FIRST_ADD_ON..).zip(&files.add_ons) {
        node(
            id,
            "LoraLoaderModelOnly",
            json!({"model": output_of(model), "lora_name": name, "strength_model": strength}),
        );
        model = id;
    }
    for (picture, seed) in (1..).zip(d.seeds) {
        let latent = picture * IDS_EACH;
        let (sampler, decode, save) = (latent + 1, latent + 2, latent + 3);
        node(
            latent,
            "EmptyLatentImage",
            json!({"width": d.width, "height": d.height, "batch_size": 1}),
        );
        node(
            sampler,
            "KSampler",
            json!({
                "model": output_of(model),
                "positive": output_of(PROMPT),
                "negative": output_of(NEGATIVE),
                "latent_image": output_of(latent),
                "seed": seed,
                "steps": p.draft.steps,
                "cfg": p.draft.cfg,
                "sampler_name": p.draft.sampler,
                "scheduler": p.draft.scheduler,
                "denoise": 1.0,
            }),
        );
        node(
            decode,
            "VAEDecode",
            json!({"samples": output_of(sampler), "vae": output_of(VAE)}),
        );
        // The job puts its own prefix here before it sends the graph.
        node(
            save,
            "SaveImage",
            json!({"images": output_of(decode), "filename_prefix": "lilith"}),
        );
    }
    Ok(Value::Object(graph))
}

/// A link to the one output of node `id`.
fn output_of(id: u32) -> Value {
    json!([id.to_string(), 0])
}

/// The first of `files` with `role`.
fn file_of(files: &Installed, role: FileRole) -> Result<&str, ErrorBody> {
    files
        .files
        .iter()
        .find_map(|(r, name)| (*r == role).then_some(name.as_str()))
        .ok_or_else(|| {
            bug(&format!(
                "No file with the role `{}` was found for the picture.",
                role.as_str()
            ))
        })
}
