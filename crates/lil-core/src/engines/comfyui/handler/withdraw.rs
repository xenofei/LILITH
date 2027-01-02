//! The withdrawal of a pending prompt while its lane is paused.

use std::sync::Weak;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::Value;

use super::live::live_shut;
use crate::engines::Engines;
use crate::engines::comfyui::client::{ComfyClient, RemoteState};
use crate::jobs::{JobFuture, JobId, Withdraw, WithdrawOutcome};

/// Withdraws a pending `comfy.prompt` prompt for a paused lane (module docs, CORE-160; plan 4a
/// ruling, 2026-10-24): only while `/queue` lists it pending, with `POST /queue {"delete"}`,
/// which never touches a running prompt, under the lock of the POST; then `/api/jobs/{id}`
/// says whether it is gone (withdrawn) or started (it runs on). When ComfyUI can't say, it is
/// asked again [`LOOK_AGAIN`] times; a prompt never seen gone isn't withdrawn (plan 4a
/// ruling, 2026-10-24): the attempt follows it on. The prompt is the attempt's own, or, before
/// it posts one, the earlier prompt it waits out, whose delete is sent at most once.
#[derive(Debug)]
pub struct ComfyWithdraw {
    engines: Weak<Engines>,
}

/// How often a withdrawal asks again where a prompt is when ComfyUI didn't say, how long it
/// waits before each, and the bound on all its looks together (a ComfyUI that takes connections
/// but doesn't answer never holds up a withdrawal for longer).
const LOOK_AGAIN: u32 = 3;
const LOOK_AGAIN_AFTER: Duration = Duration::from_millis(250);
const LOOKS_WITHIN: Duration = Duration::from_secs(5);
/// The bound on the `/queue` read and the delete together, under the POST's lock: a hung ComfyUI
/// never holds a cancel or the shutdown step's `cancel_all` for longer.
const LOCKED_WITHIN: Duration = Duration::from_secs(5);

/// Where a prompt is after a withdrawal's delete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AfterDelete {
    Gone,
    Pending,
    Started,
    Unknown,
}

impl ComfyWithdraw {
    pub fn new(engines: Weak<Engines>) -> ComfyWithdraw {
        ComfyWithdraw { engines }
    }

    /// Where `prompt_id` is now: `/api/jobs/{id}` first (absent: gone; `pending`: still
    /// queued; anything else: it started), else the fuller look of [`ComfyClient::state`].
    async fn after_delete(client: &ComfyClient, prompt_id: &str) -> AfterDelete {
        match client.job_detail(prompt_id).await {
            Ok(None) => return AfterDelete::Gone,
            Ok(Some(job)) if job.get("status").and_then(Value::as_str) == Some("pending") => {
                return AfterDelete::Pending;
            }
            Ok(Some(_)) => return AfterDelete::Started,
            Err(_) => {}
        }
        match client.state(prompt_id).await {
            Ok(RemoteState::Gone) => AfterDelete::Gone,
            Ok(RemoteState::Queued) => AfterDelete::Pending,
            Ok(RemoteState::Running | RemoteState::Done(_) | RemoteState::Cancelled) => {
                AfterDelete::Started
            }
            Err(_) => AfterDelete::Unknown,
        }
    }

    /// Where `prompt_id` went after the delete: [`ComfyWithdraw::after_delete`], asked again
    /// while ComfyUI doesn't say, all within [`LOOKS_WITHIN`] (else unknown).
    async fn looks(client: &ComfyClient, prompt_id: &str) -> AfterDelete {
        let looks = async {
            let mut after = Self::after_delete(client, prompt_id).await;
            for _ in 0..LOOK_AGAIN {
                if after != AfterDelete::Unknown {
                    break;
                }
                tokio::time::sleep(LOOK_AGAIN_AFTER).await;
                after = Self::after_delete(client, prompt_id).await;
            }
            after
        };
        tokio::time::timeout(LOOKS_WITHIN, looks)
            .await
            .unwrap_or(AfterDelete::Unknown)
    }

    async fn run(&self, job: &JobId, prompt_id: &str) -> WithdrawOutcome {
        let Some(engines) = self.engines.upgrade() else {
            return WithdrawOutcome::NotPending;
        };
        let comfy = engines.comfy();
        let (Some(live), Some(client)) = (comfy.prompts().get(job), comfy.client()) else {
            return WithdrawOutcome::NotPending;
        };
        {
            // No POST or cancel of the attempt runs while `/queue` is read and the delete sent.
            let mut posted = live.posted.lock().await;
            if !posted.may_withdraw(prompt_id) || live_shut(&live) {
                return WithdrawOutcome::NotPending;
            }
            // A waited-out prompt is asked about at each poll of a paused lane: its waiting
            // retry logs an outage once, so a `/queue` read refused or unanswered in time goes to
            // debug.
            let waited_out = posted.prompt_id.is_none();
            let locked = tokio::time::timeout(LOCKED_WITHIN, async {
                let queue = match client.queue().await {
                    Ok(queue) => queue,
                    Err(e) if waited_out => {
                        tracing::debug!(job_id = %job, prompt_id, error = %e, "/queue can't be read; the prompt is not withdrawn");
                        return Some(WithdrawOutcome::NotPending);
                    }
                    Err(e) => {
                        tracing::info!(job_id = %job, prompt_id, error = %e, "/queue can't be read; the prompt is not withdrawn");
                        return Some(WithdrawOutcome::NotPending);
                    }
                };
                if queue.running.iter().any(|e| e.prompt_id == prompt_id) {
                    return Some(WithdrawOutcome::AlreadyStarted);
                }
                if !queue.pending.iter().any(|e| e.prompt_id == prompt_id) {
                    return Some(WithdrawOutcome::NotPending);
                }
                // Its disappearance from now on is the withdrawal's, not an outside cancel.
                live.withdrawn.store(true, Ordering::SeqCst);
                posted.deleted = Some(prompt_id.to_string());
                if posted.prompt_id.is_none()
                    && let Some((_, sent)) = posted.waiting_out.as_mut()
                {
                    *sent = true;
                }
                if let Err(e) = client.delete_pending(prompt_id).await {
                    tracing::warn!(job_id = %job, prompt_id, error = %e, "the withdrawal's delete got no answer; where the prompt is decides");
                }
                None
            })
            .await;
            match locked {
                Ok(Some(outcome)) => return outcome,
                Ok(None) => {}
                // The delete may have been sent: the looks (and, unanswered, the attempt's
                // follow) decide, as for an unanswered delete.
                Err(_) if posted.deleted.as_deref() == Some(prompt_id) => {
                    tracing::warn!(job_id = %job, prompt_id, "ComfyUI didn't answer the withdrawal's delete in time");
                }
                // As for a refused read: the waiting retry logs the outage.
                Err(_) if waited_out => {
                    tracing::debug!(job_id = %job, prompt_id, "/queue didn't answer in time; the prompt is not withdrawn");
                    return WithdrawOutcome::NotPending;
                }
                Err(_) => {
                    tracing::info!(job_id = %job, prompt_id, "/queue didn't answer in time; the prompt is not withdrawn");
                    return WithdrawOutcome::NotPending;
                }
            }
        }
        // The looks run without the lock: a cancel or the shutdown step goes ahead meanwhile.
        // Whether or not the delete was answered, only where the prompt is decides; a look with
        // no answer is asked again, and still unknown it is no withdrawal.
        let after = Self::looks(client, prompt_id).await;
        let mut posted = live.posted.lock().await;
        let ours = posted.holds(prompt_id) && !posted.cancel_sent && !live_shut(&live);
        let outcome = match after {
            AfterDelete::Gone if ours => WithdrawOutcome::Withdrawn,
            // Cancelled or stopped meanwhile: that path ends the attempt.
            AfterDelete::Gone | AfterDelete::Pending | AfterDelete::Unknown => {
                WithdrawOutcome::NotPending
            }
            AfterDelete::Started => WithdrawOutcome::AlreadyStarted,
        };
        if after == AfterDelete::Unknown {
            // Recommendation B: the attempt follows it on and remembers the delete.
            tracing::warn!(job_id = %job, prompt_id, "ComfyUI doesn't say where a prompt is after the withdrawal's delete; it isn't taken as withdrawn, and the attempt follows it on");
        } else {
            posted.deleted = None;
        }
        if outcome != WithdrawOutcome::Withdrawn {
            live.withdrawn.store(false, Ordering::SeqCst);
            return outcome;
        }
        posted.cancel_sent = true;
        WithdrawOutcome::Withdrawn
    }
}

impl Withdraw for ComfyWithdraw {
    fn withdraw<'a>(
        &'a self,
        job: &'a JobId,
        external_id: &'a str,
    ) -> JobFuture<'a, WithdrawOutcome> {
        Box::pin(self.run(job, external_id))
    }
}
