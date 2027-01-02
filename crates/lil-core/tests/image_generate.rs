//! `image.generate` (Appendix H "Picture tools", "Picture jobs", "Picture recipes"; PFP-R1 to
//! PFP-R7, PFP-R12, PFP-R14): what a call refuses, what its job draws and what it records. What
//! stops a job is in `image_generate_stops.rs`.
//!
//! The tests are in `image_generate/`, one file per subject.

#[path = "common/pictures.rs"]
mod pictures;

#[path = "image_generate/call.rs"]
mod call;
#[path = "image_generate/private.rs"]
mod private;
#[path = "image_generate/recipe.rs"]
mod recipe;
#[path = "image_generate/run.rs"]
mod run;
