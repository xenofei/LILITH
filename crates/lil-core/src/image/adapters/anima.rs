//! The graphs of the Anima models: the model maker's own template in ComfyUI
//! (`image_anima_base_v1`) without its switches, with a branch for each picture; and the finish,
//! the same with one branch that starts from an enlarged picture instead of from nothing. They use
//! only node classes that ComfyUI brings itself.

use std::path::PathBuf;

use lil_protocol::{ErrorBody, codes};
use lil_schema::model_profile::{FileRole, FinishSettings, ModelProfile, PassSettings};
use serde_json::{Map, Value, json};

use super::{Draft, IDS_EACH, Texts, bug, draft_texts};
use crate::engines::comfyui::handler::PromptInput;
use crate::image::Installed;

/// Goes up with each change to a graph, so a recipe says which graph drew its pictures.
pub const ANIMA_VERSION: u32 = 1;

// The shared nodes.
const MODEL: u32 = 1;
const TEXT_ENCODER: u32 = 2;
const VAE: u32 = 3;
const PROMPT: u32 = 4;
const NEGATIVE: u32 = 5;
const PICTURE: u32 = 6;
const UPSCALER: u32 = 7;
const ENLARGED: u32 = 8;
const SCALED: u32 = 9;
const FIRST_ADD_ON: u32 = 10;
/// How many add-ons fit between the other shared nodes and the first picture's.
const MAX_ADD_ONS: usize = (IDS_EACH - FIRST_ADD_ON) as usize;

/// As [`super::draft_graph`], which has looked at the adapter and the seeds.
pub(super) fn draft_graph(
    p: &ModelProfile,
    files: &Installed,
    d: &Draft<'_>,
) -> Result<Value, ErrorBody> {
    let mut graph = Graph::default();
    let texts = draft_texts(&p.draft, d.prompt, d.negative);
    graph.loaders_and_texts(files, FileRole::Model, texts)?;
    let model = graph.add_ons(files)?;
    for (picture, seed) in (1..).zip(d.seeds) {
        let latent = picture * IDS_EACH;
        graph.node(
            latent,
            "EmptyLatentImage",
            json!({"width": d.width, "height": d.height, "batch_size": 1}),
        );
        graph.sampled(latent, model, &p.draft, *seed, 1.0);
    }
    Ok(Value::Object(graph.0))
}

/// As [`super::finish_graph`], which has looked at the adapter and has the one seed.
pub(super) fn finish_graph(
    finish: &FinishSettings,
    files: &Installed,
    d: &Draft<'_>,
    seed: u64,
    picture: PathBuf,
) -> Result<(Value, Vec<PromptInput>), ErrorBody> {
    let mut graph = Graph::default();
    let texts = draft_texts(&finish.pass, d.prompt, d.negative);
    graph.loaders_and_texts(files, FileRole::FinishModel, texts)?;
    // The name of the uploaded picture comes here before the graph is sent.
    graph.node(PICTURE, "LoadImage", json!({"image": "draft.png"}));
    graph.node(
        UPSCALER,
        "UpscaleModelLoader",
        json!({"model_name": file_of(files, FileRole::Upscaler)?}),
    );
    graph.node(
        ENLARGED,
        "ImageUpscaleWithModel",
        json!({"upscale_model": output_of(UPSCALER), "image": output_of(PICTURE)}),
    );
    // An upscaler has a factor of its own, so its picture is brought to the finished size.
    graph.node(
        SCALED,
        "ImageScale",
        json!({
            "image": output_of(ENLARGED),
            "upscale_method": "lanczos",
            "width": d.width,
            "height": d.height,
            "crop": "disabled",
        }),
    );
    let model = graph.add_ons(files)?;
    graph.node(
        IDS_EACH,
        "VAEEncode",
        json!({"pixels": output_of(SCALED), "vae": output_of(VAE)}),
    );
    graph.sampled(IDS_EACH, model, &finish.pass, seed, finish.denoise);
    let input = PromptInput {
        node: PICTURE.to_string(),
        input: "image".to_string(),
        path: picture,
        sha256: None,
    };
    Ok((Value::Object(graph.0), vec![input]))
}

/// A graph as it grows. What both kinds have is here.
#[derive(Default)]
struct Graph(Map<String, Value>);

impl Graph {
    fn node(&mut self, id: u32, class: &str, inputs: Value) {
        self.0.insert(
            id.to_string(),
            json!({"class_type": class, "inputs": inputs}),
        );
    }

    /// The loaders of the file with the role `model`, of the text encoder and of the VAE, and the
    /// two texts.
    fn loaders_and_texts(
        &mut self,
        files: &Installed,
        model: FileRole,
        texts: Texts,
    ) -> Result<(), ErrorBody> {
        self.node(
            MODEL,
            "UNETLoader",
            json!({"unet_name": file_of(files, model)?, "weight_dtype": "default"}),
        );
        self.node(
            TEXT_ENCODER,
            "CLIPLoader",
            json!({"clip_name": file_of(files, FileRole::TextEncoder)?, "type": "stable_diffusion"}),
        );
        self.node(
            VAE,
            "VAELoader",
            json!({"vae_name": file_of(files, FileRole::Vae)?}),
        );
        for (id, text) in [(PROMPT, texts.prompt), (NEGATIVE, texts.negative)] {
            self.node(
                id,
                "CLIPTextEncode",
                json!({"text": text, "clip": output_of(TEXT_ENCODER)}),
            );
        }
        Ok(())
    }

    /// The add-ons, one after another; the node whose model is sampled with.
    fn add_ons(&mut self, files: &Installed) -> Result<u32, ErrorBody> {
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
        let mut model = MODEL;
        for (id, (name, strength)) in (FIRST_ADD_ON..).zip(&files.add_ons) {
            self.node(
                id,
                "LoraLoaderModelOnly",
                json!({"model": output_of(model), "lora_name": name, "strength_model": strength}),
            );
            model = id;
        }
        Ok(model)
    }

    /// Samples the node `latent` with `pass`, and decodes and saves the picture: the three nodes
    /// after it.
    fn sampled(&mut self, latent: u32, model: u32, pass: &PassSettings, seed: u64, denoise: f64) {
        let (sampler, decode, save) = (latent + 1, latent + 2, latent + 3);
        self.node(
            sampler,
            "KSampler",
            json!({
                "model": output_of(model),
                "positive": output_of(PROMPT),
                "negative": output_of(NEGATIVE),
                "latent_image": output_of(latent),
                "seed": seed,
                "steps": pass.steps,
                "cfg": pass.cfg,
                "sampler_name": pass.sampler,
                "scheduler": pass.scheduler,
                "denoise": denoise,
            }),
        );
        self.node(
            decode,
            "VAEDecode",
            json!({"samples": output_of(sampler), "vae": output_of(VAE)}),
        );
        // The job puts its own prefix here before it sends the graph.
        self.node(
            save,
            "SaveImage",
            json!({"images": output_of(decode), "filename_prefix": "lilith"}),
        );
    }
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
