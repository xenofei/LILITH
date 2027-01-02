//! The adapters (Appendix H "Model profiles", "Picture jobs", "Finish"; PFP-R1, PFP-R13, PFP-R20):
//! each turns a profile, its files and a request into the one graph ComfyUI draws. A profile's
//! `adapter` says which: [`anima`], the one that draws finishes too, or [`qwen_image_2_1`]. What
//! their graphs share is in [`graph`].
//!
//! **Node ids.** 1 to 99 are the nodes all pictures share: the loaders, the texts, the add-ons, and
//! for a finish the picture it starts from. The nodes of picture k are k·100 to k·100 + 99, so a
//! node says which picture it belongs to ([`picture_of`]); a finish draws picture 1. The ids are
//! fixed: what the engine says of a node can be compared between two runs.

mod anima;
mod graph;
mod qwen_image_2_1;

use std::path::PathBuf;

use lil_protocol::{ErrorBody, codes};
use lil_schema::model_profile::{ModelProfile, PassSettings};
use serde_json::Value;

use super::Installed;
use crate::engines::comfyui::handler::PromptInput;

pub use anima::ANIMA_VERSION;
pub use qwen_image_2_1::QWEN_IMAGE_2_1_VERSION;

/// The most pictures of one request.
pub(super) const MAX_PICTURES: u32 = 8;
/// How many ids each picture has, and the shared nodes before the first.
const IDS_EACH: u32 = 100;

/// A request, as a graph needs it. It has no `Debug`: the texts are private and belong in no log.
pub struct Draft<'a> {
    pub prompt: &'a str,
    pub negative: &'a str,
    pub width: u32,
    pub height: u32,
    /// One for each picture, 1 to 8 of them.
    pub seeds: &'a [u64],
}

/// The texts as the graph has them. No `Debug`, as for [`Draft`].
pub struct Texts {
    pub prompt: String,
    pub negative: String,
}

/// The graph that draws one picture for each of the seeds of `d` with `p`'s quick settings.
///
/// # Errors
/// `params.invalid` for more add-ons than the graph has ids for; `core.bug` for what the caller
/// has to see to: an adapter there is, a file in `files` for each role, and 1 to 8 seeds. No
/// error holds a text of `d`. The trace id is empty: the job that asks fills it in.
pub fn draft_graph(p: &ModelProfile, files: &Installed, d: &Draft<'_>) -> Result<Value, ErrorBody> {
    if d.seeds.is_empty() || d.seeds.len() > MAX_PICTURES as usize {
        return Err(bug(&format!(
            "A graph was asked for {} pictures, and it has 1 to {MAX_PICTURES}.",
            d.seeds.len()
        )));
    }
    match p.adapter.as_str() {
        "anima" => anima::draft_graph(p, files, d),
        "qwen_image_2_1" => qwen_image_2_1::draft_graph(p, files, d),
        _ => Err(unknown_adapter(p)),
    }
}

/// The graph that makes a finished picture of the draft in the file `picture`, with `p`'s finish,
/// and the input that puts the file into it. `d` has the texts of the draft, its seed, and the size
/// of the finished picture ([`finished_size`](super::size::finished_size)).
///
/// # Errors
/// As [`draft_graph`]'s, for exactly one seed; `core.bug` too for a profile without a finish and
/// for an adapter that draws none.
pub fn finish_graph(
    p: &ModelProfile,
    files: &Installed,
    d: &Draft<'_>,
    picture: PathBuf,
) -> Result<(Value, Vec<PromptInput>), ErrorBody> {
    let &[seed] = d.seeds else {
        return Err(bug(&format!(
            "A finish was asked for {} pictures, and it makes one.",
            d.seeds.len()
        )));
    };
    let Some(finish) = &p.finish else {
        return Err(bug("The model profile of a finish has none."));
    };
    match p.adapter.as_str() {
        "anima" => anima::finish_graph(finish, files, d, seed, picture),
        // `ModelProfile::parse` lets no such profile through.
        "qwen_image_2_1" => Err(bug("The adapter `qwen_image_2_1` draws no finish.")),
        _ => Err(unknown_adapter(p)),
    }
}

/// The version of `p`'s adapter, as a recipe keeps it.
///
/// # Errors
/// `core.bug` for an adapter there isn't. The trace id is empty: the job that asks fills it in.
pub fn version(p: &ModelProfile) -> Result<u32, ErrorBody> {
    match p.adapter.as_str() {
        "anima" => Ok(ANIMA_VERSION),
        "qwen_image_2_1" => Ok(QWEN_IMAGE_2_1_VERSION),
        _ => Err(unknown_adapter(p)),
    }
}

/// Whether a negative text changes anything: at a CFG of 1 or less the sampler never looks at it.
pub fn uses_negative(pass: &PassSettings) -> bool {
    pass.cfg > 1.0
}

/// The texts a graph of `pass` has, for the recipe too. What the person wrote is never changed; the
/// pass's own text stands before it. Without [`uses_negative`] there is no negative text.
pub fn draft_texts(pass: &PassSettings, prompt: &str, negative: &str) -> Texts {
    Texts {
        prompt: joined(&pass.prefix, prompt),
        negative: if uses_negative(pass) {
            joined(&pass.negative, negative)
        } else {
            String::new()
        },
    }
}

/// The profile's `own` text, then the `given` one, with a comma between them when both are there.
fn joined(own: &str, given: &str) -> String {
    let own = own.trim_end_matches([',', ' ']);
    let comma = if own.is_empty() || given.is_empty() {
        ""
    } else {
        ", "
    };
    format!("{own}{comma}{given}")
}

/// The picture a node belongs to: 1 for the first. `None` for a shared node, and for what is no
/// id of a graph made here.
pub fn picture_of(node: &str) -> Option<u32> {
    let id: u32 = node.parse().ok()?;
    let picture = id / IDS_EACH;
    // The number written again: `0100` and `+100` are read as 100 too.
    let ours = (1..=MAX_PICTURES).contains(&picture) && id.to_string() == node;
    ours.then_some(picture)
}

/// `ModelProfile::parse` lets no such profile through.
fn unknown_adapter(p: &ModelProfile) -> ErrorBody {
    bug(&format!("There is no adapter `{}`.", p.adapter))
}

pub(super) fn bug(what: &str) -> ErrorBody {
    ErrorBody::new(
        &codes::CORE_BUG,
        format!("{what} This is a bug in LILITH."),
        "",
    )
}
