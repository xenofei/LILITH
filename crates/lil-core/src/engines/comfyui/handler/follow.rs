//! A posted prompt followed until it ends: its websocket events, the look at it every 2 s, the
//! phase its nodes give, and the wait after a cancel.

use std::time::Duration;

use base64::Engine as _;
use serde_json::json;

use super::args::judged_nodes;
use super::ending::{Ended, LOST, ended_from_history};
use super::ingest::succeeded;
use super::live::{send_cancel, send_lost_cancel};
use super::run::PromptRun;
use super::{Attempt, Keep, Left, cancel_set};
use crate::engines::EngineClass;
use crate::engines::comfyui::client::{ComfyError, RemoteState};
use crate::engines::comfyui::ws::{ComfyEvent, ComfySocket, MAX_PREVIEW_BYTES};
use crate::jobs::{JobFailure, Substatus, cancelled_error};

/// How often a followed prompt is looked at besides its websocket.
pub(super) const POLL_EVERY: Duration = Duration::from_secs(2);

/// How long a still-connected websocket must stay open after its prompt disappeared for the
/// disappearance to count as an outside cancel rather than a restart.
const RESTART_GRACE: Duration = Duration::from_secs(1);
/// How long a job told to end waits for ComfyUI to drop its prompt.
const CANCEL_WAIT: Duration = Duration::from_secs(10);
/// How long a cancelled job that keeps what was made waits for it: ComfyUI looks for a cancel only
/// between two steps, and gives the prompt's outputs only once it has stopped.
const KEPT_CANCEL_WAIT: Duration = Duration::from_secs(60);

/// The phase of a node of class type `class` (Appendix G "Phase"), the first match winning:
/// `Loader` → `loading_models`; `TextEncode` → `encoding`; `Sampler` → `sampling`; `Decode` →
/// `decoding`; starting `Save` or `Preview` → `saving`; anything else `other`.
pub fn phase_of(class: &str) -> &'static str {
    if class.contains("Loader") {
        "loading_models"
    } else if class.contains("TextEncode") {
        "encoding"
    } else if class.contains("Sampler") {
        "sampling"
    } else if class.contains("Decode") {
        "decoding"
    } else if class.starts_with("Save") || class.starts_with("Preview") {
        "saving"
    } else {
        "other"
    }
}

/// The phase from `execution_success` until the outputs are staged.
pub const INGESTING_PHASE: &str = "ingesting";

impl Attempt<'_> {
    /// Follows the prompt until it ends.
    pub(super) async fn follow(
        &mut self,
        prompt_id: &str,
        socket: Option<ComfySocket>,
    ) -> Result<PromptRun, JobFailure> {
        let mut socket = match socket {
            Some(socket) => Some(socket),
            None => self.client.connect_ws().await.ok(),
        };
        let mut poll = tokio::time::interval(POLL_EVERY);
        poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        poll.tick().await;
        let mut cancel = self.job.cancel.clone();
        let mut silent = false;
        let ended = loop {
            if self.cancelled() {
                return self.cancel_wait(prompt_id, socket).await;
            }
            tokio::select! {
                event = next_event(&mut socket) => match event {
                    None => {
                        socket = None;
                        poll.reset_immediately();
                    }
                    Some(event) => {
                        if let Some(ended) = self.on_event(prompt_id, event).await {
                            break ended;
                        }
                    }
                },
                _ = poll.tick() => match self.client.state(prompt_id).await {
                    Ok(state @ (RemoteState::Queued | RemoteState::Running)) => {
                        self.ran |= state == RemoteState::Running;
                        silent = false;
                        if socket.is_none() {
                            socket = self.client.connect_ws().await.ok();
                        }
                    }
                    Ok(RemoteState::Done(history)) => break ended_from_history(history),
                    // Withdrawn by a pause: the runner ends the attempt.
                    Ok(RemoteState::Cancelled | RemoteState::Gone) if self.withdrawn() => {}
                    Ok(RemoteState::Cancelled) => break Ended::Interrupted,
                    Ok(RemoteState::Gone) => {
                        // The withdrawal's delete took after all (recommendation B).
                        if self.live.posted.lock().await.deleted.as_deref() == Some(prompt_id) {
                            break Ended::Withdrawn;
                        }
                        // A restart closes the websocket; a queued prompt someone cancelled
                        // disappears while it stays connected.
                        break if still_connected(&mut socket).await {
                            Ended::Interrupted
                        } else {
                            Ended::Lost
                        };
                    }
                    Err(e) => {
                        // Silence is not a lost prompt: only the core's own engine stopping
                        // proves that.
                        if !silent {
                            tracing::warn!(prompt_id, error = %e, "ComfyUI doesn't answer about the job's prompt; the job keeps waiting");
                            silent = true;
                        }
                        if self.endpoint.class == EngineClass::Owned
                            && self.comfy.owned_gone(self.endpoint.pid)
                        {
                            break Ended::Lost;
                        }
                    }
                },
                () = cancel_set(&mut cancel) => {}
            }
        };
        // With no websocket it may have run between two looks.
        self.ran |= socket.is_none();
        self.ended(prompt_id, ended).await
    }

    /// The job's progress (CORE-117), unless it is the one last reported.
    fn report_progress(&mut self, value: u64, max: u64, node: Option<String>) {
        let now = Some((value, max, node));
        if self.last_progress == now {
            return;
        }
        if let Some((value, max, node)) = &now {
            self.job.progress(*value, *max, node.as_deref());
        }
        self.last_progress = now;
    }

    /// One websocket event of the followed prompt; `Some` once it ended.
    async fn on_event(&mut self, prompt_id: &str, event: ComfyEvent) -> Option<Ended> {
        if event.prompt_id().is_some_and(|p| p != prompt_id) {
            return None;
        }
        self.ran |= event.prompt_id().is_some();
        match event {
            ComfyEvent::ExecutionStart { .. } => {
                self.execution_started();
                if let Some(gpu) = self.comfy.gpu_name() {
                    self.job.set_engine_device(&gpu);
                }
                self.job.set_substatus(Substatus::Executing).await;
            }
            ComfyEvent::Cached { nodes, .. } => {
                self.job.mark_cached(&nodes);
                self.cached.extend(nodes);
            }
            ComfyEvent::Executing { node, .. } => {
                if let Some(node) = &node {
                    self.job.node_started();
                    let class = self.classes.get(node).map_or("", String::as_str);
                    self.job.set_phase(phase_of(class));
                }
                self.node = node;
            }
            ComfyEvent::Progress { value, max, .. } => {
                let node = self.node.clone();
                self.report_progress(value, max, node);
                self.job.measured();
            }
            ComfyEvent::ProgressState {
                node, value, max, ..
            } => {
                // A node's own one-unit state is no measurable progress.
                if max > 1 && self.node.as_deref() == Some(node.as_str()) {
                    self.job.measured();
                }
                self.report_progress(value, max, Some(node));
            }
            ComfyEvent::Executed { .. } => {}
            ComfyEvent::Success { .. } => {
                // Every node the prompt executes but the nodes whose `filename_prefix` the
                // suite sets served from the cache: every judged node was reused (CORE-117; plan
                // 4a ruling, 2026-10-24: only those run again).
                let info = self.comfy.graph_info(&self.client).await.ok();
                let judged = judged_nodes(&self.graph, info.as_ref().map(|i| &*i.object_info));
                if !judged.is_empty() && judged.iter().all(|n| self.cached.contains(n)) {
                    self.job.set_all_cached();
                }
                return Some(Ended::Success(None));
            }
            ComfyEvent::Error {
                exception_type,
                message,
                ..
            } => {
                return Some(Ended::Error {
                    exception_type,
                    message,
                });
            }
            // Withdrawn by a pause: the runner ends the attempt.
            ComfyEvent::Interrupted { .. } if self.withdrawn() => {}
            ComfyEvent::Interrupted { .. } => return Some(Ended::Interrupted),
            // Only while the job's own prompt executes: before that, a preview is another
            // prompt's.
            ComfyEvent::Preview { format, bytes } if self.started.is_some() => {
                if bytes.len() <= MAX_PREVIEW_BYTES {
                    let data_b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                    self.job.events.publish(
                        &format!("preview:{}", self.job.id),
                        json!({"format": format.wire(), "data_b64": data_b64}),
                    );
                } else {
                    tracing::debug!(bytes = bytes.len(), "a preview over 1 MB is dropped");
                }
            }
            ComfyEvent::Preview { .. } => {}
        }
        None
    }

    /// How long the attempt, told to end, waits for ComfyUI to drop its prompt. One that gives way
    /// or is paused keeps nothing, so it waits no longer than any other.
    fn stop_wait(&self) -> Duration {
        if self.keep == Keep::WhatWasMade && self.job.cancelling() {
            KEPT_CANCEL_WAIT
        } else {
            CANCEL_WAIT
        }
    }

    /// The job was cancelled: the per-job cancel is (being) sent by `cancel_in_engine`; the
    /// attempt ends once ComfyUI no longer has the prompt queued or running, or after
    /// [`Attempt::stop_wait`]. A cancel that came after the last output finds a prompt that worked:
    /// a job that keeps what was made ends with it.
    async fn cancel_wait(
        &mut self,
        prompt_id: &str,
        mut socket: Option<ComfySocket>,
    ) -> Result<PromptRun, JobFailure> {
        // `cancel_in_engine` sends it; should it have come before the prompt was known, it is
        // sent here, still once.
        send_cancel(&self.live, &self.client, self.job.id.as_str()).await;
        let began = tokio::time::Instant::now();
        // Whether ComfyUI has let the prompt go.
        let mut let_go = false;
        loop {
            // A core that stops keeps nothing.
            if self.keep == Keep::WhatWasMade && self.shut() {
                break;
            }
            // Read each time: a job that gives way may be cancelled meanwhile.
            let wait = self.stop_wait();
            tokio::select! {
                event = next_event(&mut socket) => match event {
                    None => socket = None,
                    Some(event) => {
                        if event.prompt_id() != Some(prompt_id) {
                            continue;
                        }
                        self.ran = true;
                        match event {
                            // It starts while its cancel is on the way, or is heard of only now.
                            ComfyEvent::ExecutionStart { .. } => self.execution_started(),
                            ComfyEvent::Success { .. }
                            | ComfyEvent::Error { .. }
                            | ComfyEvent::Interrupted { .. } => {
                                let_go = true;
                                break;
                            }
                            _ => {}
                        }
                    }
                },
                () = tokio::time::sleep(Duration::from_millis(250)) => {
                    match self.client.state(prompt_id).await {
                        Ok(state @ (RemoteState::Queued | RemoteState::Running)) => {
                            self.ran |= matches!(state, RemoteState::Running);
                            send_lost_cancel(&self.live, &self.client, self.job.id.as_str()).await;
                        }
                        Ok(RemoteState::Done(_) | RemoteState::Cancelled | RemoteState::Gone) => {
                            let_go = true;
                            break;
                        }
                        // Busy with a step, it may miss one answer. With no connection it is gone,
                        // and the history with it.
                        Err(e)
                            if self.stop_wait() > CANCEL_WAIT
                                && !matches!(e, ComfyError::Refused(_)) => {}
                        Err(_) => break,
                    }
                }
                () = tokio::time::sleep_until(began + wait) => {
                    // Cancelled since `wait` was read.
                    if self.stop_wait() > wait {
                        continue;
                    }
                    tracing::warn!(prompt_id, "ComfyUI still has the cancelled job's prompt");
                    break;
                }
            }
        }
        if let_go {
            self.left = Left::Unwanted;
        }
        let failure = JobFailure::Final(cancelled_error(&self.job.trace_id));
        // With no websocket it may have run between two looks.
        self.ran |= socket.is_none();
        let stopped = self.stopped(prompt_id, &failure, let_go).await;
        if let Some(stopped) = &stopped
            && succeeded(&stopped.history)
        {
            return self.ingest(prompt_id, Some(stopped.history.clone())).await;
        }
        self.report_window(false);
        if stopped.is_none() && self.cancelled_and_lost(prompt_id).await {
            return Err(self.lost(prompt_id, LOST).await);
        }
        self.keep_made(prompt_id, failure, stopped).await
    }

    /// Whether ComfyUI stopped or restarted while a job that keeps its pictures was being
    /// cancelled: it no longer knows a prompt that ran, or nobody is there to ask. What it had
    /// saved is salvaged then, as for every lost prompt.
    async fn cancelled_and_lost(&self, prompt_id: &str) -> bool {
        let kept = self.keep == Keep::WhatWasMade && self.job.cancelling() && !self.shut();
        kept && self.ran
            && matches!(
                self.client.state(prompt_id).await,
                Ok(RemoteState::Gone) | Err(ComfyError::Refused(_))
            )
    }
}

/// The next event of `socket`; never ready without one. `None` once it closed.
async fn next_event(socket: &mut Option<ComfySocket>) -> Option<ComfyEvent> {
    match socket {
        Some(socket) => socket.next().await,
        None => std::future::pending().await,
    }
}

/// Whether `socket` stays open for [`RESTART_GRACE`] (events meanwhile are dropped: the
/// prompt they would be about is gone). A closed or missing socket is `false`.
async fn still_connected(socket: &mut Option<ComfySocket>) -> bool {
    if socket.is_none() {
        return false;
    }
    let deadline = tokio::time::Instant::now() + RESTART_GRACE;
    loop {
        tokio::select! {
            event = next_event(socket) => {
                if event.is_none() {
                    *socket = None;
                    return false;
                }
            }
            () = tokio::time::sleep_until(deadline) => return true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Appendix G's phase table, the first match winning.
    #[test] // spec: CORE-117
    fn the_phase_follows_the_node_class() {
        for (class, phase) in [
            ("CheckpointLoaderSimple", "loading_models"),
            ("LoraLoaderModelOnly", "loading_models"),
            ("CLIPTextEncode", "encoding"),
            ("KSampler", "sampling"),
            ("SamplerCustomAdvanced", "sampling"),
            ("VAEDecode", "decoding"),
            ("SaveImage", "saving"),
            ("PreviewImage", "saving"),
            ("EmptyImage", "other"),
            ("ImageSave", "other"),
            // The first match wins: a loader that decodes loads.
            ("DecoderLoader", "loading_models"),
            ("", "other"),
        ] {
            assert_eq!(phase_of(class), phase, "{class:?}");
        }
    }
}
