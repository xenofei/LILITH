//! What follows a saved backup in the drive's repository (OPS-080, OPS-081; Appendix L
//! "Retention and the monthly check"): the check when it is due, the two `forget` policies and
//! `prune`.
//!
//! Each step runs under OPS-081's stale-lock rule ([`Restic::run_unlocking`]). The steps run
//! in that order and the first that fails or is cancelled ends them: the backup is kept whatever
//! happens here, and the step's failure is the run's `failed_step` (a `warning`, Appendix L).
//!
//! **No old backup goes while the drive may be damaged** (OPS-080). An old backup can then be
//! the only good one, so after a check that failed, for whatever reason, or was cancelled,
//! nothing is removed until a check passes. No state of its own keeps that: such a check is
//! still due ([`check_due`]), so every later run checks before it removes anything.
//!
//! **The check's sample.** `restic check --read-data-subset=<n>/12` ([`CHECK_PARTS`]) reads a
//! twelfth of the repository's packs: `n` goes from 1 to 12 and moves on by one each time a
//! check passes on that repository (after 12 it is 1 again), so twelve passing checks, about a
//! year of monthly ones, read every pack once. A failed check is run again on the same twelfth.

use lil_protocol::codes;
use serde_json::json;

use super::drive::Missing;
use super::records::{self, Learned, Step};
use super::restic::{End, Failure, Outcome, Restic};
use super::run;
use crate::events::{Op, PlacedSink};
use crate::state::StateDb;

/// The parts `check --read-data-subset=<n>/<parts>` splits the packs into (module docs).
pub const CHECK_PARTS: u32 = 12;

/// A check that passed this long ago (30 days) or more is due again.
pub const CHECK_EVERY_SECS: i64 = 30 * 24 * 3600;

/// The `forget` policy of the backups you start (OPS-080): 7 daily, 4 weekly and 12 monthly ones
/// and, besides them, every one of the last 7 days (restic keeps a backup when any one option
/// asks for it).
pub const FORGET_MANUAL: &[&str] = &[
    "forget",
    "--group-by",
    "host,tags",
    "--tag",
    "manual",
    "--keep-within",
    "7d",
    "--keep-daily",
    "7",
    "--keep-weekly",
    "4",
    "--keep-monthly",
    "12",
];

/// The `forget` policy of the copies taken before a migration or a risky step: one `--tag`
/// each, so a backup with either is matched (OPS-080).
pub const FORGET_PRE: &[&str] = &[
    "forget",
    "--group-by",
    "host,tags",
    "--tag",
    "pre-migration",
    "--tag",
    "pre-risky",
    "--keep-within",
    "90d",
];

/// Whether a check is due (Appendix L): no check has passed on the repository, the newest one
/// failed, or the last one that passed ended [`CHECK_EVERY_SECS`] or more before `now` (Unix
/// seconds).
pub fn check_due(learned: &Learned, now: i64) -> bool {
    if learned.check_failed {
        return true;
    }
    learned
        .check_ok
        .is_none_or(|ok| now.saturating_sub(ok) >= CHECK_EVERY_SECS)
}

/// The twelfth the next check reads (module docs): the one after the last passing check's.
pub fn check_round(learned: &Learned) -> u32 {
    learned.check_round % CHECK_PARTS + 1
}

/// The check's arguments for the twelfth `round`.
pub fn check_args(round: u32) -> Vec<String> {
    vec![
        "check".to_string(),
        format!("--read-data-subset={round}/{CHECK_PARTS}"),
    ]
}

/// What a run reports while retention runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetentionPhase {
    /// `forget` and `prune` ("Removing old backups").
    Retention,
    /// The check ("Checking the backups").
    Check,
}

/// The step that failed, with its error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepFailed {
    pub step: Step,
    pub code: &'static str,
    pub message: String,
    /// restic's text for a `backup.tool` failure ([`run::tool_detail`]).
    pub detail: Option<String>,
    /// Why the backups weren't there, for `backup.destination_missing`.
    pub missing: Option<Missing>,
}

/// How retention ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Retained {
    /// Every step ran (the check only when it was due).
    Done,
    /// A step failed; the later ones didn't run.
    Failed(StepFailed),
    /// The run was cancelled during a step; the later ones didn't run.
    Cancelled,
}

/// What retention needs.
pub struct RetentionCtx<'a> {
    /// restic for the destination's repository.
    pub restic: &'a Restic,
    /// The suite database: what the check learned is kept there.
    pub db: &'a StateDb,
    /// The destination's label, for the messages.
    pub label: &'a str,
    /// Looks why the backups aren't there, when restic finds no repository.
    pub look: &'a (dyn Fn() -> Missing + Send + Sync),
    /// Now, Unix seconds.
    pub now: i64,
    /// Hears each phase as it starts.
    pub on_phase: &'a (dyn Fn(RetentionPhase) + Send + Sync),
    /// Hears what goes wrong beside a step's own result (QA-106).
    pub diagnostics: &'a PlacedSink,
}

/// Retention for `destination` (module docs): the check when it is due, then the removal of old
/// backups.
pub async fn run(ctx: &RetentionCtx<'_>, destination: &str) -> Retained {
    if let Err(stop) = check_when_due(ctx, destination).await {
        return stop;
    }
    (ctx.on_phase)(RetentionPhase::Retention);
    for (step, args) in [
        (Step::Retention, FORGET_MANUAL),
        (Step::Retention, FORGET_PRE),
        (Step::Prune, &["prune"][..]),
    ] {
        let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
        if let Err(stop) = ended(ctx, step, call(ctx.restic, args).await) {
            return stop;
        }
    }
    Retained::Done
}

/// The check of `destination`'s repository, when it is due. Its result is recorded in the suite
/// database: when it passed and which twelfth it read, or that it failed (due again).
///
/// # Errors
/// The check failed or was cancelled: how retention ends.
async fn check_when_due(ctx: &RetentionCtx<'_>, destination: &str) -> Result<(), Retained> {
    let learned = match records::learned(ctx.db, destination).await {
        Ok(learned) => {
            ctx.diagnostics.passed(
                &codes::CORE_UPKEEP_FAILED,
                Op::new("backup.read_checks", destination),
            );
            learned
        }
        Err(e) => {
            // Without what the last checks did, the check runs: it is the safe side.
            tracing::warn!(
                destination,
                kind = e.kind(),
                "the backup checks' record can't be read"
            );
            ctx.diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                Op::new("backup.read_checks", destination),
                "When a drive's backups were last checked couldn't be read, so they are checked now.",
                json!({"destination": destination, "error": e.kind()}),
            );
            Learned::default()
        }
    };
    if !check_due(&learned, ctx.now) {
        return Ok(());
    }
    (ctx.on_phase)(RetentionPhase::Check);
    let round = check_round(&learned);
    let result = ended(ctx, Step::Check, call(ctx.restic, check_args(round)).await);
    let recorded = match &result {
        Ok(()) => records::set_check_passed(ctx.db, destination, ctx.now, round).await,
        Err(Retained::Failed(failed)) => {
            // Its plain line: the warning line and `lil doctor` embed it, with nothing below.
            records::set_check_failed(ctx.db, destination, run::plain(&failed.message)).await
        }
        Err(_) => Ok(()),
    };
    if let Err(e) = recorded {
        tracing::warn!(
            destination,
            kind = e.kind(),
            "the backup check's result can't be recorded"
        );
        ctx.diagnostics.report(
            &codes::CORE_RECORD_FAILED,
            Op::new("backup.record_check", destination),
            "The result of a check of a drive's backups couldn't be written down.",
            json!({"destination": destination, "error": e.kind()}),
        );
    } else {
        ctx.diagnostics.passed(
            &codes::CORE_RECORD_FAILED,
            Op::new("backup.record_check", destination),
        );
    }
    tracing::info!(
        destination,
        round,
        passed = result.is_ok(),
        "the backup check ran"
    );
    result
}

/// One restic call under OPS-081, off the async threads.
async fn call(restic: &Restic, args: Vec<String>) -> Outcome {
    let restic = restic.clone();
    tokio::task::spawn_blocking(move || restic.run_unlocking(&args, |_| {}))
        .await
        .unwrap_or_else(|e| {
            tracing::error!(
                panicked = e.is_panic(),
                "a retention step's restic call stopped unexpectedly"
            );
            Outcome::Failed(Failure::new(End::Unexpected, ""))
        })
}

/// A step's outcome: on to the next step, or how retention stops.
fn ended(ctx: &RetentionCtx<'_>, step: Step, outcome: Outcome) -> Result<(), Retained> {
    let label = ctx.label;
    let failed = |code: &'static str, message: String, missing: Option<Missing>| {
        Err(Retained::Failed(StepFailed {
            step,
            code,
            message,
            detail: None,
            missing,
        }))
    };
    match outcome {
        Outcome::Ok => Ok(()),
        Outcome::Cancelled => Err(Retained::Cancelled),
        Outcome::NoRepo => {
            let missing = (ctx.look)();
            failed(
                codes::BACKUP_DESTINATION_MISSING.code,
                run::missing_message(label, missing),
                Some(missing),
            )
        }
        Outcome::WrongPassword => failed(
            codes::BACKUP_WRONG_PASSWORD.code,
            run::wrong_password_message(label),
            None,
        ),
        // Exit codes 3 and 11 (after the retry) mean nothing here but a failure.
        other @ (Outcome::Failed(_) | Outcome::Partial(_) | Outcome::Locked) => {
            let failure = Failure::of(other).expect("a failure");
            Err(Retained::Failed(StepFailed {
                step,
                code: codes::BACKUP_TOOL.code,
                message: run::tool_message(&failure, label),
                detail: run::tool_detail(&failure),
                missing: None,
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 24 * 3600;

    /// Due with no passing check, after a failed one, and 30 days or more after the last that
    /// passed; not at 29 days.
    #[test] // spec: OPS-080
    fn the_check_is_due_after_30_days() {
        let now = 1_900_000_000;
        let passed = |days: i64| Learned {
            check_ok: Some(now - days * DAY),
            check_round: 4,
            ..Learned::default()
        };
        assert!(check_due(&Learned::default(), now), "never checked");
        assert!(!check_due(&passed(29), now));
        assert!(check_due(&passed(30), now));
        assert!(check_due(&passed(31), now));
        assert!(check_due(&passed(400), now));
        let failed = Learned {
            check_failed: true,
            ..passed(1)
        };
        assert!(check_due(&failed, now), "a failed check is due again");
    }

    /// The twelfth moves on by one with each passing check, and after 12 is 1 again; a failed
    /// check doesn't move it, so the same twelfth is read again.
    #[test] // spec: OPS-080
    fn the_check_reads_the_next_twelfth() {
        let at = |round: u32, failed: bool| Learned {
            check_round: round,
            check_failed: failed,
            ..Learned::default()
        };
        assert_eq!(check_round(&at(0, false)), 1);
        assert_eq!(check_round(&at(1, false)), 2);
        assert_eq!(check_round(&at(11, false)), 12);
        assert_eq!(check_round(&at(12, false)), 1);
        assert_eq!(check_round(&at(4, true)), 5);
        assert_eq!(check_args(5), ["check", "--read-data-subset=5/12"]);
    }
}
