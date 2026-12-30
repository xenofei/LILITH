//! `job_held` (QA-109): a queued job that a lane's pause or a restart has held for
//! [`JOB_HELD_AFTER`] is a fault at `process:lil-core`, keyed by its job id; with none, the
//! queue is healthy. The hold is counted from the later of when the job last began to wait and
//! when the hold began (`Jobs::held_jobs`: the lane's pause, or the restart hold's row write,
//! so a core's restart doesn't start the count again); a job that runs is never held.

use std::time::Duration;

use serde_json::json;

use super::{Component, DetectorFuture, Diagnostics, Observed, Seen};
use crate::events::CORE_PROCESS;

/// A job held this long is a finding (Appendix M "Values").
pub const JOB_HELD_AFTER: Duration = Duration::from_secs(10 * 60);

pub(super) fn run(d: &Diagnostics) -> DetectorFuture<'_> {
    Box::pin(async move {
        let Some(sources) = d.detector_sources() else {
            return Vec::new();
        };
        let held = (sources.held_jobs)();
        let after = sources.job_held_after.as_secs();
        let now = d
            .clock
            .utc_now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |t| i64::try_from(t.as_secs()).unwrap_or(i64::MAX));
        let mut seen: Vec<Seen> = held
            .into_iter()
            .filter_map(|(id, held_from)| {
                // A clock gone back shows no wait.
                let waited = u64::try_from(now.saturating_sub(held_from)).unwrap_or(0);
                (waited >= after).then(|| Seen {
                    component: Component::Process,
                    subject: CORE_PROCESS.to_string(),
                    key: id,
                    observed: Observed::Fault {
                        message: format!(
                            "A job has been held in the queue for {} minutes by a paused queue or \
                             a restart; it starts once you resume it",
                            waited / 60
                        ),
                        data: json!({"held_s": waited}),
                    },
                })
            })
            .collect();
        if seen.is_empty() {
            seen.push(Seen {
                component: Component::Process,
                subject: CORE_PROCESS.to_string(),
                key: "queue".to_string(),
                observed: Observed::Healthy,
            });
        }
        seen
    })
}
