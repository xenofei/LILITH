//! What a job keeps of a prompt that was stopped ([`Keep::WhatWasMade`]): the outputs ComfyUI
//! made before a cancel or an error that ends the job, and no files of its earlier attempts.

use std::collections::HashSet;

use lil_protocol::{ErrorBody, RetryPolicy};
use serde_json::Value;

use super::Attempt;
use super::ingest::output_files;
use super::run::PromptRun;
use crate::engines::comfyui::salvage;
use crate::jobs::{JobFailure, RETRY_ACTION, cancelled_error};

/// What becomes of the outputs a prompt made before it was stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// They stay in ComfyUI's folder, and the attempt ends with its error.
    Nothing,
    /// When the job ends with the stop (it was cancelled, or ComfyUI's error is one the job
    /// system doesn't retry), they are taken as those of a prompt that worked, and the result
    /// says why it stopped ([`PromptRun::stopped`]); with none, the attempt ends with its error.
    /// An attempt that ends for another reason (the job gives way or is paused, the error is
    /// retried, ComfyUI lost the prompt) keeps nothing. Once the job ends, what its earlier
    /// attempts left in ComfyUI's output folder is removed. ComfyUI gives the outputs once it has
    /// stopped, so a cancelled job waits up to a minute for that.
    WhatWasMade,
}

/// What an attempt that ended without a result says of the files its job has in ComfyUI's output
/// folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Left {
    /// The attempt sent no prompt and learned nothing of an earlier one's.
    AsBefore,
    /// ComfyUI is done with the attempt's prompt, and the job may run again: should it end instead,
    /// nobody wants them.
    Unwanted,
    /// They stay. ComfyUI may still be drawing, a picture could not be fetched, or the core stops;
    /// or the attempt ended the job, and has removed what may go.
    Stays,
}

/// A stopped prompt whose job ends with it.
pub(super) struct Stopped {
    /// What the job ends with.
    error: ErrorBody,
    /// The prompt's `/history` entry, which lists what it made.
    pub(super) history: Value,
}

impl Attempt<'_> {
    /// The error the job ends with after `failure`, when it keeps what was made; `None` when it
    /// keeps nothing. Whether an error is final is what the failure itself says: the runner never
    /// retries [`JobFailure::Final`], and an out of memory is `Retryable` only while attempts are
    /// left ([`super::OOM_RETRIES`]).
    fn ends_with(&self, failure: &JobFailure) -> Option<ErrorBody> {
        // A core that stops doesn't wait for more of ComfyUI's answers.
        if self.keep == Keep::Nothing || self.shut() {
            return None;
        }
        match failure {
            JobFailure::Final(_) | JobFailure::Retryable(_) if self.job.cancelling() => {
                Some(cancelled_error(&self.job.trace_id))
            }
            // Told to end without a cancel: the job gives way or was withdrawn, and runs again.
            JobFailure::Final(error) if !self.cancelled() => Some(error.clone()),
            _ => None,
        }
    }

    /// The end of a prompt that `failure` stopped, when the job ends with it, keeps what was made
    /// and ComfyUI has a history of the prompt. It is waited for only when ComfyUI has let the
    /// prompt go (`let_go`) and the prompt may have run: one that never ran has none, and made
    /// nothing.
    pub(super) async fn stopped(
        &mut self,
        prompt_id: &str,
        failure: &JobFailure,
        let_go: bool,
    ) -> Option<Stopped> {
        let error = self.ends_with(failure)?;
        let history = if self.ran && let_go {
            self.wait_history(prompt_id).await.ok()?
        } else {
            let history = self.client.history(prompt_id).await.ok()?;
            if history.is_none() && let_go {
                self.listed = Some(HashSet::new());
            }
            history?
        };
        Some(Stopped { error, history })
    }

    /// `failure`, or the run with what the prompt made before it, when that is to be kept and
    /// there is any. The attempt's window is reported before this.
    pub(super) async fn keep_made(
        &mut self,
        prompt_id: &str,
        failure: JobFailure,
        stopped: Option<Stopped>,
    ) -> Result<PromptRun, JobFailure> {
        let Some(Stopped { error, history }) = stopped else {
            return Err(failure);
        };
        if output_files(&history).is_empty() {
            self.listed = Some(HashSet::new());
            return Err(failure);
        }
        let run = self.ingest(prompt_id, Some(history)).await?;
        if run.files.is_empty() {
            return Err(failure);
        }
        tracing::info!(
            prompt_id,
            outputs = run.files.len(),
            "the prompt was stopped; the outputs it made before are kept"
        );
        Ok(PromptRun {
            stopped: Some(JobFailure::Final(without_retry(error))),
            ..run
        })
    }

    /// Whether the job ends with `result`, as far as the attempt can tell.
    pub(super) fn ends_job(&self, result: &Result<PromptRun, JobFailure>) -> bool {
        match result {
            Ok(_) => true,
            Err(JobFailure::Final(_)) if !self.cancelled() => true,
            Err(JobFailure::Final(_) | JobFailure::Retryable(_)) => self.job.cancelling(),
            Err(JobFailure::Interrupted { .. } | JobFailure::Unknown(_)) => false,
        }
    }

    /// Removes the files that earlier attempts of the job left in ComfyUI's output folder, once
    /// `result` ends the job. None while it will run again: ComfyUI may serve the next attempt
    /// from its cache, which names the old files. None either when what this attempt made isn't
    /// known.
    pub(super) async fn remove_left_behind(&self, result: &Result<PromptRun, JobFailure>) {
        if self.keep == Keep::Nothing || !self.ends_job(result) || self.shut() {
            return;
        }
        let own = match &self.listed {
            Some(listed) => listed.clone(),
            None if self.left == Left::AsBefore => HashSet::new(),
            None => return,
        };
        if let Some(root) = &self.endpoint.root {
            salvage::remove_left_behind(root, &self.prefix, own).await;
        }
    }
}

/// `error` for a result that is kept: nothing retries the job any more, neither the core nor a
/// "Retry the job".
fn without_retry(mut error: ErrorBody) -> ErrorBody {
    error.fix.take_if(|fix| fix.ui_action.id == RETRY_ACTION);
    if error.retry == RetryPolicy::Auto {
        error.retry = RetryPolicy::AfterResolve;
    }
    error
}
