//! Everything that ends or interrupts `image.generate` (IMG-142; CORE-038, CORE-128, CORE-163):
//! which of the pictures are kept, what the job says, what is left in ComfyUI's folder and in the
//! staging folder, and what stands among the recent errors.
//!
//! The usual request is three pictures with the seeds 7, 8 and 9. A call of the `cli` session is an
//! agent's, whose job may give way or run again by itself; one of the test app is the owner's.
//! ComfyUI is the fake one (QA-038); durations are failure deadlines and poll pauses only (QA-031).

#[path = "common/pictures.rs"]
mod pictures;

#[path = "image_generate_stops/after.rs"]
mod after;
#[path = "image_generate_stops/again.rs"]
mod again;
#[path = "image_generate_stops/crash.rs"]
mod crash;
#[path = "image_generate_stops/kept.rs"]
mod kept;
#[path = "image_generate_stops/lost.rs"]
mod lost;
#[path = "image_generate_stops/none.rs"]
mod none;
#[path = "image_generate_stops/record.rs"]
mod record;
#[path = "image_generate_stops/way.rs"]
mod way;
