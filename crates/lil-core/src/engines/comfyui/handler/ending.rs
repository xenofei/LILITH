//! How a prompt ended, and what that makes of its job: the failure and its advice, the execution
//! windows, and the salvage of a lost prompt.

use lil_protocol::codes;
use serde_json::Value;

use super::Attempt;
use super::errors::{error, is_oom, untrusted, without_texts};
use super::ingest::succeeded;
use super::keep::{Keep, Left};
use super::run::PromptRun;
use crate::engines::comfyui::salvage::{self, Staging};
use crate::jobs::{ExecWindow, JobFailure, MAX_ATTEMPTS, RETRY_ACTION, cancelled_error};

/// How often an out-of-memory failure of a local job is retried (ARCH-072): attempts 1 and 2.
pub const OOM_RETRIES: u32 = 2;
// An out of memory the handler wants retried always has an attempt left, so `Final` alone says
// that the job ends with an engine error.
const _: () = assert!(OOM_RETRIES < MAX_ATTEMPTS);
/// The advice of the out-of-memory failure that ends a job (CORE-163; Appendix G).
pub const OOM_ADVICE: &str = "Close other programs that use the GPU, or choose the model \
                              profile's lighter variant, then retry.";
/// The same advice for a job with external side effects, never retried on its own: a retry
/// runs the paid call again (plan 4a ruling, 2026-10-24).
pub const OOM_ADVICE_PAID: &str = "Close other programs that use the GPU, or choose the model \
                                   profile's lighter variant. Retrying runs the paid call \
                                   again, and it is charged again.";

/// Why a job is interrupted whose prompt ComfyUI no longer knows.
pub(super) const LOST: &str = "ComfyUI restarted or stopped during the job and lost its prompt";

/// How a followed prompt ended, before its outcome is made.
pub(super) enum Ended {
    Success(Option<Value>),
    Error {
        exception_type: String,
        message: String,
    },
    /// Cancelled in ComfyUI: by the job, the shutdown step or an outside client.
    Interrupted,
    /// Lost in a restart (or with the core's own engine).
    Lost,
    /// Gone after a withdrawal's delete whose outcome nobody saw (recommendation B).
    Withdrawn,
}

impl Attempt<'_> {
    /// The prompt executes from now on, as far as the attempt can tell.
    pub(super) fn execution_started(&mut self) {
        self.started = Some(self.comfy.clock.monotonic());
        self.comfy.job_started(self.job.id.as_str());
    }

    /// The window from `execution_start` to now, if the prompt started: with the engine's
    /// processes as they are now (the interpreter a venv launcher started included, ARCH-064),
    /// else the endpoint's own process; none when neither is known, so no window ever names a
    /// pid that isn't the engine's.
    pub(super) fn window(&self, ok: bool) -> Option<ExecWindow> {
        let start = self.started?;
        let mut engine_pids = self.comfy.pids();
        if engine_pids.is_empty() {
            engine_pids.extend(self.endpoint.pid.filter(|p| *p != 0));
        }
        if engine_pids.is_empty() {
            tracing::warn!(job_id = %self.job.id, "the engine's processes are unknown; the job's execution window is not reported");
            return None;
        }
        Some(ExecWindow {
            engine_pids,
            start,
            end: self.comfy.clock.monotonic(),
            ok,
        })
    }

    /// Reports the windows of a run whose prompt succeeded but whose outputs could not be
    /// taken, as not `ok`: the GPU time was spent whatever the outcome (CORE-065).
    pub(super) fn report_failed_windows(&self, windows: &[ExecWindow]) {
        for w in windows {
            self.job.add_window(ExecWindow {
                ok: false,
                ..w.clone()
            });
        }
    }

    /// Reports the window of a run that didn't succeed (CORE-065).
    pub(super) fn report_window(&mut self, ok: bool) {
        if let Some(w) = self.window(ok) {
            self.job.add_window(w);
        }
        self.started = None;
    }

    pub(super) async fn ended(
        &mut self,
        prompt_id: &str,
        ended: Ended,
    ) -> Result<PromptRun, JobFailure> {
        if !matches!(ended, Ended::Success(_)) {
            self.report_window(false);
        }
        let failure = match ended {
            Ended::Success(history) => return self.ingest(prompt_id, history).await,
            Ended::Error {
                exception_type,
                message,
            } => {
                self.left = Left::Unwanted;
                self.engine_error(&exception_type, &message).await
            }
            Ended::Interrupted if self.shut() => {
                self.lost(prompt_id, "the core stopped during the job")
                    .await
            }
            Ended::Interrupted if self.cancelled() => {
                JobFailure::Final(cancelled_error(&self.job.trace_id))
            }
            Ended::Interrupted => JobFailure::Final(error(
                &codes::COMFYUI_EXECUTION_FAILED,
                "The prompt was cancelled from outside the suite; it is not run again.",
                self.job,
            )),
            Ended::Lost => self.lost(prompt_id, LOST).await,
            Ended::Withdrawn => {
                // It never ran.
                self.left = Left::AsBefore;
                // Never cancelled after this; the runner holds the job (or requeues it) with
                // the id in `withdrawn_id`, and the next attempt's gone-check keeps it once.
                self.live.posted.lock().await.cancel_sent = true;
                tracing::info!(
                    prompt_id,
                    "a prompt whose withdrawal nobody saw is gone: it was withdrawn"
                );
                self.job.late_withdrawn(prompt_id).await;
                JobFailure::Retryable(error(
                    &codes::COMFYUI_UNREACHABLE,
                    "The paused lane's withdrawal took the prompt out of ComfyUI after all; the \
                     job waits again.",
                    self.job,
                ))
            }
        };
        let stopped = self.stopped(prompt_id, &failure, true).await;
        self.keep_made(prompt_id, failure, stopped).await
    }

    /// An `execution_error` (ARCH-060, ARCH-072).
    async fn engine_error(&self, exception_type: &str, message: &str) -> JobFailure {
        let text = without_texts(&format!("{exception_type}: {message}"), &self.graph);
        if !is_oom(exception_type, message) {
            return JobFailure::Final(untrusted(
                error(
                    &codes::COMFYUI_EXECUTION_FAILED,
                    "ComfyUI could not run the prompt; the detail is ComfyUI's own text.",
                    self.job,
                ),
                &text,
            ));
        }
        let retry = !self.external && self.job.attempt <= OOM_RETRIES;
        // The failure that ends the job says what ran out and what to try (CORE-163; Appendix
        // G "Out of memory").
        let message = if retry {
            "ComfyUI ran out of GPU memory.".to_string()
        } else if self.external {
            "ComfyUI ran out of GPU memory. The job has external side effects, so it was not \
             retried."
                .to_string()
        } else {
            format!("ComfyUI ran out of GPU memory, also on {OOM_RETRIES} retries.")
        };
        let mut e = untrusted(
            error(&codes::COMFYUI_OUT_OF_MEMORY, message, self.job),
            &text,
        );
        if !retry {
            // Paid work gets no one-click retry: its fix is to look at the job, and the runner
            // adds no `job.retry` hint to a fix of its own (plan 4a ruling, 2026-10-24).
            let (id, label, advice) = if self.external {
                ("show_job", "Show the job", OOM_ADVICE_PAID)
            } else {
                (RETRY_ACTION, "Retry the job", OOM_ADVICE)
            };
            e.fix = Some(lil_protocol::Fix {
                ui_action: lil_protocol::UiAction {
                    id: id.to_string(),
                    label: label.to_string(),
                },
                agent_hint: None,
                user_hint: Some(advice.to_string()),
            });
        }
        if !retry && !self.external {
            return JobFailure::Final(e);
        }
        // Free, then read the VRAM again (before a retry; and for paid work, which is never
        // retried on its own, so the engine is usable again).
        match self.client.free(true, true).await {
            Ok(()) => match self.client.system_stats().await {
                Ok(stats) => tracing::info!(
                    vram_free = %stats["devices"][0]["vram_free"],
                    "ComfyUI freed its memory after running out"
                ),
                Err(e) => tracing::warn!(error = %e, "the VRAM could not be read after /free"),
            },
            Err(e) => {
                tracing::warn!(error = %e, "ComfyUI's /free after running out of memory failed")
            }
        }
        // A prompt with external side effects ran (and may have been charged): never again
        // on its own (CORE-128). A local one is retried (the runner's backoff).
        if retry {
            JobFailure::Retryable(e)
        } else {
            JobFailure::Final(e)
        }
    }

    /// The prompt is gone: the job is interrupted, with what it wrote salvaged by its prefix
    /// (when `root` is known). A job that keeps its pictures lets their staging folder go at once,
    /// so they are listed as orphans while the core runs on.
    pub(super) async fn lost(&mut self, prompt_id: &str, why: &str) -> JobFailure {
        tracing::warn!(prompt_id, "{why}");
        // What can't be salvaged stays where it is.
        self.left = Left::Stays;
        let mut salvaged = Vec::new();
        if let Some(root) = &self.endpoint.root {
            match Staging::for_job(self.job, self.comfy.local_dir()).await {
                Ok(staging) => {
                    salvaged = salvage::salvage(root, &self.prefix, &staging).await.files;
                    if let (Keep::WhatWasMade, Some(open)) = (self.keep, &self.job.workspace) {
                        staging.let_go(&open.store).await;
                    }
                }
                Err(e) => {
                    tracing::warn!(code = %e.code, error = %e.message, "nowhere to salvage the job's outputs");
                }
            }
        }
        JobFailure::Interrupted {
            error: error(&codes::COMFYUI_UNREACHABLE, format!("{why}."), self.job),
            salvaged,
        }
    }
}

/// How a prompt ended, from its `/history` entry.
pub(super) fn ended_from_history(history: Value) -> Ended {
    if succeeded(&history) {
        return Ended::Success(Some(history));
    }
    let messages = history["status"]["messages"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for m in messages.iter().rev() {
        match m.get(0).and_then(Value::as_str) {
            Some("execution_error") => {
                let data = &m[1];
                return Ended::Error {
                    exception_type: data["exception_type"].as_str().unwrap_or("").to_string(),
                    message: data["exception_message"].as_str().unwrap_or("").to_string(),
                };
            }
            Some("execution_interrupted") => return Ended::Interrupted,
            _ => {}
        }
    }
    Ended::Error {
        exception_type: String::new(),
        message: "ComfyUI recorded the prompt as failed without an error message".to_string(),
    }
}
