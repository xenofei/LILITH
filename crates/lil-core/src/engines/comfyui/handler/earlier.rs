//! What an earlier attempt sent, or the job this one re-runs: read from the job's row, and
//! settled with ComfyUI before anything new is posted.

use lil_protocol::codes;

use super::errors::{error, stopping, unreachable};
use super::follow::POLL_EVERY;
use super::ingest::succeeded;
use super::{Attempt, cancel_set};
use crate::engines::comfyui::client::RemoteState;
use crate::jobs::{JobCtx, JobFailure, WithdrawOutcome, cancelled_error, record};

/// Ends a waiting retry's logged outage (`silent`) once ComfyUI answers again: one line as it
/// ends, matching the one as it began.
fn answered_again(silent: &mut bool, prompt_id: &str) {
    if *silent {
        tracing::info!(
            prompt_id,
            "ComfyUI answers again about the prompt a retry waits out"
        );
        *silent = false;
    }
}

/// The prompt id an earlier attempt persisted (CORE-120), and the one a pause withdrew
/// (`withdrawn_id`, CORE-160), read from the job's row. A row that can't be read is no answer: a
/// job with external side effects ends `Unknown`, since an earlier prompt may have been sent and
/// paid for; any other job is retried later. Never "no earlier prompt", which would post a new
/// one.
pub(super) async fn earlier_prompt(job: &JobCtx) -> Result<Earlier, JobFailure> {
    let read = async {
        let Some(row) = record::get(&job.state, job.id.as_str()).await? else {
            return Ok(Earlier::default());
        };
        // A `withdrawn_id` the row copied from the job it re-runs is that job's prompt.
        let of = match (&row.withdrawn_id, &row.retry_of) {
            (Some(old), Some(of)) => record::get(&job.state, of)
                .await?
                .filter(|r| r.withdrawn_id.as_ref() == Some(old)),
            _ => None,
        };
        Ok::<_, crate::state::StateError>(Earlier {
            external_id: row.external_id,
            withdrawn_id: row.withdrawn_id,
            inherited: of.is_some(),
            inherited_external: of.is_some_and(|r| r.external_side_effects),
        })
    };
    match read.await {
        Ok(earlier) => Ok(earlier),
        Err(e) => {
            tracing::error!(answered = true, job_id = %job.id, error = %e, "the job's row can't be read before its attempt");
            let e = error(
                &codes::STATE_UNAVAILABLE,
                "The job's state can't be read, so whether an earlier attempt sent its prompt \
                 is unknown.",
                job,
            );
            Err(if job.spec.external_side_effects {
                JobFailure::Unknown(e)
            } else {
                JobFailure::Retryable(e)
            })
        }
    }
}

/// What a job's row says about prompts posted before its attempt ([`earlier_prompt`]).
#[derive(Debug, Default)]
pub(super) struct Earlier {
    pub(super) external_id: Option<String>,
    pub(super) withdrawn_id: Option<String>,
    /// `withdrawn_id` is the prompt of the job this one re-runs, not its own.
    pub(super) inherited: bool,
    /// That job has external side effects: its prompt is never deleted.
    pub(super) inherited_external: bool,
}

impl Attempt<'_> {
    /// The prompt a pause withdrew (the row's `withdrawn_id`, CORE-160), asked about before a
    /// new one is posted, as an earlier attempt's is (CORE-120): `/api/jobs/{old}`, then
    /// `/history/{old}` (and `/queue`). Still in ComfyUI, or done with outputs, it is the
    /// job's prompt again and is followed (`Some`); gone, a new one may be posted (`None`).
    /// `withdrawn_id` is cleared only with that answer, so after a stop, a crash or a restart
    /// hold the next attempt asks again: the work never runs twice. A prompt `inherited` from
    /// the job this one re-runs is never taken over (its outputs carry that job's prefix): while
    /// it waits or runs, nothing is posted and the attempt is retried; once it ended or is gone,
    /// a new prompt is posted. `inherited_external`: that job has external side effects, so its
    /// prompt is never deleted.
    pub(super) async fn settle_withdrawn(
        &self,
        old: &str,
        inherited: bool,
        inherited_external: bool,
    ) -> Result<Option<String>, JobFailure> {
        let follow = match self.client.state(old).await {
            Ok(RemoteState::Queued | RemoteState::Running) if inherited => {
                tracing::info!(prompt_id = %old, "the prompt of the job this one re-runs is still in ComfyUI; the job waits for it");
                self.wait_out(old, !(self.external || inherited_external))
                    .await?;
                false
            }
            Ok(RemoteState::Queued | RemoteState::Running) => {
                tracing::warn!(prompt_id = %old, "a withdrawn prompt is still in ComfyUI; it is followed");
                true
            }
            Ok(RemoteState::Done(history)) => !inherited && succeeded(&history),
            Ok(RemoteState::Gone | RemoteState::Cancelled) => false,
            // Nothing is known: the row keeps it, and it is asked about again next time.
            Err(e) => return Err(unreachable(&e, self.job)),
        };
        let follow = follow.then_some(old);
        self.job
            .settle_withdrawn(follow)
            .await
            .map_err(JobFailure::Final)?;
        Ok(follow.map(str::to_string))
    }

    /// Waits, holding the lane, until `old`, the prompt of the job this one re-runs, is neither
    /// pending nor running, asking ComfyUI every [`POLL_EVERY`] (Appendix G, plan 4a ruling,
    /// 2026-10-24). A cancel ends the attempt cancelled, the shutdown step interrupted; a look
    /// that gets no answer is `comfyui.unreachable` (retried; the row keeps the id).
    ///
    /// The withdrawal (CORE-160; Appendix H "Jobs"): at each look, while a reason of the job's
    /// lane covers it and `deletable` (neither job has external side effects), `old` is withdrawn
    /// the way a pause withdraws a pending prompt ([`JobCtx::withdraw_waited_out`], then
    /// [`super::ComfyWithdraw`] under the POST's lock): deleted only while `/queue` lists it
    /// pending, and at most once per attempt; one that started runs on and is waited out.
    /// Withdrawn, the attempt ends and the job waits again (`queue_paused`), its row still naming
    /// `old` until the next attempt knows it gone; that attempt then makes its own first post
    /// (CORE-120).
    ///
    /// Scope: this withdrawal covers a retry inside `wait_out`. A lane paused before the retry is
    /// dispatched (it is held at once and never waits), and a second retry held behind the first,
    /// leave their inherited prompts alone.
    async fn wait_out(&self, old: &str, deletable: bool) -> Result<(), JobFailure> {
        self.live.posted.lock().await.waiting_out = Some((old.to_string(), false));
        let waited = self.wait_out_looks(old, deletable).await;
        self.live.posted.lock().await.waiting_out = None;
        waited
    }

    /// [`Attempt::wait_out`]'s looks. While the lane is paused and the withdrawal can still be
    /// tried, a look that gets no answer doesn't end the attempt: the withdrawal is tried again
    /// at the next poll. Once its delete was sent, or the prompt started, no more withdrawal is
    /// asked for in this attempt. Such an outage is logged once as it starts and once as ComfyUI
    /// answers again, never per poll.
    async fn wait_out_looks(&self, old: &str, deletable: bool) -> Result<(), JobFailure> {
        let mut cancel = self.job.cancel.clone();
        // A prompt that started never waits in the queue again: no more withdrawals.
        let mut started = false;
        // ComfyUI has answered none of the paused looks since the outage was logged.
        let mut silent = false;
        loop {
            tokio::select! {
                () = tokio::time::sleep(POLL_EVERY) => {}
                () = cancel_set(&mut cancel) => {}
            }
            if self.cancelled() {
                return Err(JobFailure::Final(cancelled_error(&self.job.trace_id)));
            }
            if self.shut() {
                return Err(stopping(self.job));
            }
            // The withdrawal is still to be tried at a later poll, should this one get no
            // answer.
            let mut retry_withdrawal = false;
            if deletable && !started && !self.waited_out_delete_sent().await {
                match self.job.withdraw_waited_out(old).await {
                    WithdrawOutcome::Withdrawn => {
                        answered_again(&mut silent, old);
                        return Err(JobFailure::Retryable(error(
                            &codes::COMFYUI_UNREACHABLE,
                            "The job's lane was paused while it waited for the earlier \
                             attempt's prompt, which was taken out of ComfyUI's queue; it waits \
                             again.",
                            self.job,
                        )));
                    }
                    WithdrawOutcome::AlreadyStarted => {
                        answered_again(&mut silent, old);
                        started = true;
                    }
                    WithdrawOutcome::NotPending => {
                        retry_withdrawal =
                            self.job.lane_paused() && !self.waited_out_delete_sent().await;
                    }
                }
            }
            let look = self.client.state(old).await;
            if look.is_ok() {
                answered_again(&mut silent, old);
            }
            match look {
                Ok(RemoteState::Queued | RemoteState::Running) => {}
                Ok(_) => return Ok(()),
                // Nothing is posted meanwhile: the attempt only waits on.
                Err(e) if retry_withdrawal => {
                    if !silent {
                        tracing::info!(prompt_id = %old, error = %e, "ComfyUI doesn't answer while the lane is paused; the retry waits on and tries the withdrawal again at each poll");
                        silent = true;
                    }
                }
                Err(e) => return Err(unreachable(&e, self.job)),
            }
        }
    }

    /// A withdrawal sent its delete for the prompt this attempt waits out.
    async fn waited_out_delete_sent(&self) -> bool {
        self.live
            .posted
            .lock()
            .await
            .waiting_out
            .as_ref()
            .is_some_and(|(_, sent)| *sent)
    }
}
