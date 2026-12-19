//! Diagnostics names other crates need without depending on `lil-core` (plan DF, PDF-R2).
//!
//! `lil dev fix-check` reads a bug-fix commit's `Detector: <id>` trailer against [`DETECTORS`];
//! `lil-cli` depends on this crate, not on `lil-core`. The detector registry in `lil-core`
//! (plan DF Task 15) will assert that its ids are exactly these.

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
