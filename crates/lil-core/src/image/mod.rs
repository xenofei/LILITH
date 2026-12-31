//! The `image` module (CORE-014; Appendix H "Model profiles" and "Picture tools", PFP-R7): what
//! the picture tools need to know before a picture is made.
//!
//! - [`profiles`]: which model profile a picture is made with ([`choose`]).
//! - [`files`]: whether that profile's files are there, as far as that is known without reading
//!   one ([`state`]), and for certain, asked of the engine that will draw ([`check`]).
//! - [`adapters`]: the graph that a profile and a request become.
//! - [`recipe`]: what a run keeps of them, so the graph can be built again.
//! - [`size`]: the sizes a model draws.
//! - [`generate`]: `image.generate`, its job and the run it records.
//! - [`rescue`]: the pictures an earlier core left in ComfyUI's folder.
//! - [`tools`] has `image.profiles`, and registers both tools.
//!
//! The engines answer in files, folders and names; which file has which role, and what a person
//! is told, is this module's. Like the other product modules it is registered by `server`, and
//! none of the modules it uses names it.

pub mod adapters;
pub mod files;
pub mod generate;
pub mod profiles;
pub mod recipe;
pub mod rescue;
pub mod size;
pub mod tools;
mod words;

pub use files::{Absence, Installed, MissingFile, State, check, missing_error, state};
pub use generate::GenerateHandler;
pub use profiles::{Chosen, choose, profile_hash};
pub use tools::register_image_tools;

/// The type of an asset that holds pictures.
const IMAGE_ASSET: &str = "image";

/// Whether a job of `kind` draws pictures into a run of its asset.
fn is_picture_job(kind: &str) -> bool {
    kind == generate::args::GENERATE_KIND
}

/// The tools' module (CORE-014).
pub const IMAGE_MODULE: &str = "image";
