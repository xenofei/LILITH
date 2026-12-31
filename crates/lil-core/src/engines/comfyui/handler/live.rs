//! The suite's own prompts in ComfyUI while their attempts run: the lock that a POST, a cancel
//! and a withdrawal share, the per-job cancel, and the shutdown step that closes the gate.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::engines::comfyui::client::{ComfyClient, RemoteState};
use crate::jobs::JobId;

/// The suite's own prompts in ComfyUI, by job (cancel, the `CancelEnginePrompts` step,
/// `engines.status`'s `suite_job`).
#[derive(Debug, Default)]
pub(crate) struct SuitePrompts {
    live: Mutex<Prompts>,
}

#[derive(Debug, Default)]
struct Prompts {
    jobs: HashMap<String, Arc<Live>>,
    /// Set by the `CancelEnginePrompts` step: no attempt enters, none posts.
    closed: bool,
    /// Every prompt id the suite's attempts took up or minted in this core run, claimed
    /// before the POST: the outside-jobs poll tells the suite's prompts apart by id only.
    ids: HashSet<String>,
}

/// One running `comfy.prompt` attempt.
#[derive(Debug, Default)]
pub(crate) struct Live {
    /// Held across the POST and across a cancel: a prompt is cancelled only after it was
    /// posted, and never posted once cancelled or once the shutdown step ran.
    pub(super) posted: tokio::sync::Mutex<Posted>,
    /// The shutdown step ran: the job ends interrupted.
    pub(super) shutdown: AtomicBool,
    /// A pause is withdrawing (or withdrew) the prompt: its disappearance is no outside cancel,
    /// and the attempt ends once the runner tells it.
    pub(super) withdrawn: AtomicBool,
}

#[derive(Debug, Default)]
pub(super) struct Posted {
    pub(super) prompt_id: Option<String>,
    pub(super) cancel_sent: bool,
    /// The cancel got no answer or a refusal: ComfyUI may not know of it.
    cancel_lost: bool,
    /// A withdrawal sent its delete for this prompt id and never saw where the prompt went
    /// (plan 4a ruling, 2026-10-24): finding it gone later is the withdrawal's doing, not an
    /// outside cancel.
    pub(super) deleted: Option<String>,
    /// The prompt of the job this one re-runs, which the attempt waits out before it posts
    /// its own (`wait_out`), and whether a withdrawal sent its delete already: a paused lane's
    /// withdrawal may delete it once, never twice.
    pub(super) waiting_out: Option<(String, bool)>,
}

impl Posted {
    /// Whether `prompt_id` is the one the attempt follows: its own once posted, else the
    /// earlier prompt it waits out.
    pub(super) fn holds(&self, prompt_id: &str) -> bool {
        match (&self.prompt_id, &self.waiting_out) {
            (Some(own), _) => own == prompt_id,
            (None, Some((old, _))) => old == prompt_id,
            (None, None) => false,
        }
    }

    /// Whether a withdrawal may still delete `prompt_id`: [`Posted::holds`] it, no cancel was
    /// sent, and, for a waited-out prompt, no delete was sent for it yet.
    pub(super) fn may_withdraw(&self, prompt_id: &str) -> bool {
        self.holds(prompt_id)
            && !self.cancel_sent
            && (self.prompt_id.is_some()
                || self.waiting_out.as_ref().is_some_and(|(_, sent)| !sent))
    }
}

impl SuitePrompts {
    fn lock(&self) -> std::sync::MutexGuard<'_, Prompts> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Registers an attempt; `None` once the shutdown step ran.
    pub(super) fn enter(self: &Arc<Self>, job: &JobId) -> Option<LiveGuard> {
        let live = Arc::new(Live::default());
        let mut prompts = self.lock();
        if prompts.closed {
            return None;
        }
        prompts.jobs.insert(job.to_string(), live.clone());
        Some(LiveGuard {
            prompts: self.clone(),
            job: job.to_string(),
            live,
        })
    }

    pub(super) fn get(&self, job: &JobId) -> Option<Arc<Live>> {
        self.lock().jobs.get(job.as_str()).cloned()
    }

    /// The job whose prompt is in ComfyUI now, if any.
    pub(crate) fn current(&self) -> Option<String> {
        self.lock().jobs.keys().next().cloned()
    }

    /// Claims `prompt_id` as the suite's, before it is posted or followed.
    pub(crate) fn claim(&self, prompt_id: &str) {
        self.lock().ids.insert(prompt_id.to_string());
    }

    /// Every prompt id the suite claimed in this core run ([`SuitePrompts::claim`]).
    pub(crate) fn prompt_ids(&self) -> HashSet<String> {
        self.lock().ids.clone()
    }

    /// The `CancelEnginePrompts` step: the gate closes (no attempt enters or posts any more),
    /// and every posted suite prompt gets its per-job cancel once.
    pub(crate) async fn cancel_all(&self, client: &ComfyClient) {
        let live: Vec<(String, Arc<Live>)> = {
            let mut prompts = self.lock();
            prompts.closed = true;
            for live in prompts.jobs.values() {
                live.shutdown.store(true, Ordering::SeqCst);
            }
            prompts
                .jobs
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        };
        for (job, live) in live {
            send_cancel(&live, client, &job).await;
        }
    }
}

/// Posts the per-job cancel of `live`'s prompt, once, after its POST.
pub(super) async fn send_cancel(live: &Live, client: &ComfyClient, job: &str) {
    let mut posted = live.posted.lock().await;
    let Some(prompt_id) = posted.prompt_id.clone() else {
        return;
    };
    if posted.cancel_sent {
        return;
    }
    posted.cancel_sent = true;
    posted.cancel_lost = !post_cancel(client, &prompt_id, job).await;
}

/// Posts a cancel that was lost once more, for a ComfyUI that answers again and still has the
/// prompt.
pub(super) async fn send_lost_cancel(live: &Live, client: &ComfyClient, job: &str) {
    let mut posted = live.posted.lock().await;
    if let Some(prompt_id) = posted.prompt_id.clone()
        && posted.cancel_lost
    {
        posted.cancel_lost = !post_cancel(client, &prompt_id, job).await;
    }
}

/// The per-job cancel of `prompt_id`; whether ComfyUI took it.
async fn post_cancel(client: &ComfyClient, prompt_id: &str, job: &str) -> bool {
    let sent = client.cancel(prompt_id).await;
    match &sent {
        Ok(()) => tracing::info!(
            job_id = job,
            prompt_id,
            "the suite's prompt was cancelled in ComfyUI"
        ),
        Err(e) => tracing::warn!(job_id = job, prompt_id, error = %e, "the per-job cancel failed"),
    }
    sent.is_ok()
}

/// How often, and how many times, an abandoned prompt is looked at after its cancel
/// ([`cancel_if_it_lands_late`]).
const LATE_LOOK_EVERY: Duration = Duration::from_secs(2);
const LATE_LOOKS: u32 = 5;

/// A prompt ComfyUI was still validating when its per-job cancel came (the cancel found nothing)
/// can still land and run. For about 10 s it is looked at every 2 s, and cancelled once if it
/// shows up queued or running; a prompt that is done or cancelled ends the watch. It runs on its
/// own, after the job has ended.
pub(super) fn cancel_if_it_lands_late(client: ComfyClient, prompt_id: String, job: String) {
    tokio::spawn(async move {
        for _ in 0..LATE_LOOKS {
            tokio::time::sleep(LATE_LOOK_EVERY).await;
            match client.state(&prompt_id).await {
                Ok(RemoteState::Queued | RemoteState::Running) => {
                    match client.cancel(&prompt_id).await {
                        Ok(()) => tracing::info!(
                            job_id = job,
                            prompt_id,
                            "an abandoned prompt that landed late was cancelled in ComfyUI"
                        ),
                        Err(e) => {
                            tracing::warn!(job_id = job, prompt_id, error = %e, "the late cancel of an abandoned prompt failed")
                        }
                    }
                    return;
                }
                Ok(RemoteState::Done(_) | RemoteState::Cancelled) => return,
                Ok(RemoteState::Gone) | Err(_) => {}
            }
        }
    });
}

/// Removes the attempt from [`SuitePrompts`] when it ends.
pub(super) struct LiveGuard {
    prompts: Arc<SuitePrompts>,
    job: String,
    pub(super) live: Arc<Live>,
}

impl Drop for LiveGuard {
    fn drop(&mut self) {
        let mut prompts = self.prompts.lock();
        if prompts
            .jobs
            .get(&self.job)
            .is_some_and(|l| Arc::ptr_eq(l, &self.live))
        {
            prompts.jobs.remove(&self.job);
        }
    }
}

/// The shutdown step ran for `live`'s attempt.
pub(super) fn live_shut(live: &Live) -> bool {
    live.shutdown.load(Ordering::SeqCst)
}
