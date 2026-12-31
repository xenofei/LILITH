//! The `image` module (CORE-014; Appendix H "Model profiles" and "Picture tools", PFP-R7): what
//! the picture tools need to know before a picture is made.
//!
//! - [`profiles`]: which model profile a picture is made with ([`choose`]).
//! - [`files`]: whether that profile's files are there, as far as that is known without reading
//!   one ([`state`]), and for certain, asked of the engine that will draw ([`check`]).
//! - [`adapters`]: the graph that a profile and a request become.
//! - [`recipe`]: what a run keeps of them, so the graph can be built again.
//! - [`size`]: the sizes a model draws.
//! - [`generate`]: `image.generate` and its job.
//! - [`finish`]: `image.finish` and its job.
//! - [`job`]: what every picture job does, and the run it records.
//! - [`rescue`]: the pictures an earlier core left in ComfyUI's folder.
//! - [`tools`] has `image.profiles`, and registers all three tools.
//!
//! The engines answer in files, folders and names; which file has which role, and what a person
//! is told, is this module's. Like the other product modules it is registered by `server`, and
//! none of the modules it uses names it.

pub mod adapters;
mod asset;
pub mod files;
pub mod finish;
pub mod generate;
pub mod job;
pub mod profiles;
pub mod recipe;
pub mod rescue;
pub mod size;
pub mod tools;
mod words;

use std::sync::Weak;

use crate::engines::Engines;

pub use files::{
    Absence, Installed, MissingFile, State, check, finish_files, missing_error, state,
};
pub use job::PictureHandler;
pub use profiles::{Chosen, choose, profile_hash};
pub use tools::register_image_tools;

/// The type of an asset that holds pictures.
const IMAGE_ASSET: &str = "image";

/// The handler of each kind of job that draws pictures; each is a completion too.
pub fn picture_handlers(engines: &Weak<Engines>) -> Vec<PictureHandler> {
    vec![
        generate::job::handler(engines.clone()),
        finish::job::handler(engines.clone()),
    ]
}

/// The kinds of the jobs that draw pictures into a run of their asset.
const PICTURE_JOBS: &[&str] = &[generate::args::GENERATE_KIND, finish::FINISH_KIND];

/// The tools' module (CORE-014).
pub const IMAGE_MODULE: &str = "image";
