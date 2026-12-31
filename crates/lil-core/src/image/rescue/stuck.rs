//! The pictures that stay in ComfyUI's folder, and what is said of them.

use std::collections::BTreeMap;
use std::io;

use lil_protocol::codes;
use lil_protocol::words::counted;
use serde_json::json;

use crate::events::Op;
use crate::jobs::JobId;
use crate::state::StateError;
use crate::store::{Store, StoreError, WsPath};

/// The pictures that stay in ComfyUI's folder until the next start.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Stuck {
    /// The jobs, each with how many of its pictures.
    pub(super) jobs: BTreeMap<JobId, usize>,
    /// The ended jobs can't be listed, so one that had no picture yet isn't known.
    pub(super) unlisted: bool,
    /// The code and the words of the last reason.
    code: String,
    why: String,
}

impl Stuck {
    pub(super) fn add(&mut self, job: &JobId, pictures: usize, code: String, why: String) {
        *self.jobs.entry(job.clone()).or_default() += pictures;
        (self.code, self.why) = (code, why);
    }

    /// The workspace's list of jobs, or a job in it, can't be read.
    pub(super) fn unread(&mut self, e: &StateError) {
        self.code = codes::STATE_UNAVAILABLE.code.to_string();
        self.why = format!("the workspace's jobs can't be read ({})", e.kind());
    }

    pub(super) fn is_empty(&self) -> bool {
        self.jobs.is_empty() && !self.unlisted
    }

    pub(super) fn tell(&self, store: &Store) {
        let pictures: usize = self.jobs.values().sum();
        tracing::info!(pictures, code = %self.code, "pictures of an earlier core run stay in ComfyUI's folder");
        let jobs: Vec<&str> = self.jobs.keys().map(JobId::as_str).collect();
        let data = json!({"jobs": jobs, "code": self.code});
        if jobs.is_empty() {
            store.diagnostics().report(
                &codes::CORE_UPKEEP_FAILED,
                Op::of("image.rescue"),
                &format!(
                    "Pictures that stopped jobs left in ComfyUI's output folder may stay there. \
                     The next start tries again: {}",
                    self.why
                ),
                data,
            );
            return;
        }
        store.diagnostics().report(
            &codes::CORE_UPKEEP_FAILED,
            Op::of("image.rescue"),
            &format!(
                "Of the pictures that stopped jobs left in ComfyUI's output folder, {} couldn't be \
                 brought into the workspace. They stay there, and the next start tries again: {}",
                counted(pictures, "picture", "pictures"),
                self.why
            ),
            data,
        );
    }
}

/// The store's code for a failed file call.
pub(super) fn code_of(e: &io::Error) -> String {
    StoreError::io(&WsPath::from_disk(String::new()), e).code()
}
