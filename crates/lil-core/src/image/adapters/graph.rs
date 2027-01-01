//! What the adapters' graphs share (PFP-R20): a graph as it grows, the loaders, the add-ons, the
//! nodes around each picture's sampler, and how a node names another one or a file.
//!
//! The ids 1 to 3 are the loaders', and the add-ons start at 10; what is between is the adapter's.

use lil_protocol::{ErrorBody, codes};
use lil_schema::model_profile::FileRole;
use serde_json::{Map, Value, json};

use super::{Draft, IDS_EACH, bug};
use crate::image::Installed;

// The shared nodes that every graph has.
pub(super) const MODEL: u32 = 1;
pub(super) const TEXT_ENCODER: u32 = 2;
pub(super) const VAE: u32 = 3;
const FIRST_ADD_ON: u32 = 10;
/// How many add-ons fit between the other shared nodes and the first picture's.
const MAX_ADD_ONS: usize = (IDS_EACH - FIRST_ADD_ON) as usize;

/// A graph as it grows.
#[derive(Default)]
pub(super) struct Graph(Map<String, Value>);

impl Graph {
    pub(super) fn node(&mut self, id: u32, class: &str, inputs: Value) {
        self.0.insert(
            id.to_string(),
            json!({"class_type": class, "inputs": inputs}),
        );
    }

    /// The loaders of the file with the role `model`, of the text encoder, which ComfyUI loads as
    /// one of the type `encoder`, and of the VAE.
    pub(super) fn loaders(
        &mut self,
        files: &Installed,
        model: FileRole,
        encoder: &str,
    ) -> Result<(), ErrorBody> {
        self.node(
            MODEL,
            "UNETLoader",
            json!({"unet_name": file_of(files, model)?, "weight_dtype": "default"}),
        );
        self.node(
            TEXT_ENCODER,
            "CLIPLoader",
            json!({"clip_name": file_of(files, FileRole::TextEncoder)?, "type": encoder}),
        );
        self.node(
            VAE,
            "VAELoader",
            json!({"vae_name": file_of(files, FileRole::Vae)?}),
        );
        Ok(())
    }

    /// The add-ons, one after another; the node whose model is sampled with.
    pub(super) fn add_ons(&mut self, files: &Installed) -> Result<u32, ErrorBody> {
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

    /// The node `id` a picture of `d` is drawn from.
    pub(super) fn empty_latent(&mut self, id: u32, d: &Draft<'_>) {
        self.node(
            id,
            "EmptyLatentImage",
            json!({"width": d.width, "height": d.height, "batch_size": 1}),
        );
    }

    /// Decodes and saves what the node `sampler` has drawn: the two nodes after it.
    pub(super) fn saved(&mut self, sampler: u32) {
        let (decode, save) = (sampler + 1, sampler + 2);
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

    pub(super) fn done(self) -> Value {
        Value::Object(self.0)
    }
}

/// A link to the first output of node `id`.
pub(super) fn output_of(id: u32) -> Value {
    json!([id.to_string(), 0])
}

/// The first of `files` with `role`.
pub(super) fn file_of(files: &Installed, role: FileRole) -> Result<&str, ErrorBody> {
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
