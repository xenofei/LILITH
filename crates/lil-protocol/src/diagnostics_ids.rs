//! Diagnostics names other crates need without depending on `lil-core` (plan DF, PDF-R2).
//!
//! `lil dev fix-check` reads a bug-fix commit's `Detector: <id>` trailer against [`DETECTORS`];
//! `lil-cli` depends on this crate, not on `lil-core`. `lil-core`'s tests assert that its
//! detector registry, with the app's detector and the one still to come, has exactly these ids
//! (`crates/lil-core/tests/diagnostics_detectors.rs`).

/// The id of every detector plan DF builds (QA-109 and the git lock).
pub const DETECTORS: &[&str] = &[
    "frozen_interface",
    "disk_filling",
    "job_held",
    "engine_exited",
    "telemetry_memory_only",
    "log_capped",
    "git_lock",
];
