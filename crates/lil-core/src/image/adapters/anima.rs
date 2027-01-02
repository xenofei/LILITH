//! The graphs of the Anima models: the model maker's own template in ComfyUI
//! (`image_anima_base_v1`) without its switches, with a branch for each picture; and the finish,
//! the same with one branch that starts from an enlarged picture instead of from nothing. They use
//! only node classes that ComfyUI brings itself.

use std::path::PathBuf;

use lil_protocol::ErrorBody;
use lil_schema::model_profile::{FileRole, FinishSettings, ModelProfile, PassSettings};
use serde_json::{Value, json};

use super::graph::{Graph, TEXT_ENCODER, VAE, file_of, output_of};
use super::{Draft, IDS_EACH, Texts, draft_texts};
use crate::engines::comfyui::handler::PromptInput;
use crate::image::Installed;

/// Goes up with each change to a graph, so a recipe says which graph drew its pictures.
pub const ANIMA_VERSION: u32 = 1;

// The shared nodes beside the loaders.
const PROMPT: u32 = 4;
const NEGATIVE: u32 = 5;
const PICTURE: u32 = 6;
const UPSCALER: u32 = 7;
const ENLARGED: u32 = 8;
const SCALED: u32 = 9;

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
        graph.empty_latent(latent, d);
        graph.sampled(latent, model, &p.draft, *seed, 1.0);
    }
    Ok(graph.done())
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
    Ok((graph.done(), vec![input]))
}

impl Graph {
    /// The loaders, with the file with the role `model`, and the two texts.
    fn loaders_and_texts(
        &mut self,
        files: &Installed,
        model: FileRole,
        texts: Texts,
    ) -> Result<(), ErrorBody> {
        self.loaders(files, model, "stable_diffusion")?;
        for (id, text) in [(PROMPT, texts.prompt), (NEGATIVE, texts.negative)] {
            self.node(
                id,
                "CLIPTextEncode",
                json!({"text": text, "clip": output_of(TEXT_ENCODER)}),
            );
        }
        Ok(())
    }

    /// Samples the node `latent` with `pass`, and decodes and saves the picture: the three nodes
    /// after it.
    fn sampled(&mut self, latent: u32, model: u32, pass: &PassSettings, seed: u64, denoise: f64) {
        let sampler = latent + 1;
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
        self.saved(sampler);
    }
}
