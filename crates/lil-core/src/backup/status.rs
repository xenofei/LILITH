//! The backup state that every status line is built from (Appendix L `backup.status`, "Words";
//! APP-134, OPS-084, OPS-085): [`status`] derives the answer from each destination's record,
//! what runs learned about it and whether its drive is here now, and the run that is out.
//!
//! **`state`**, the first that applies: `running` while a run is out; `failed` when the newest
//! run of any destination ended `failed` ([`failed`]: a drive that was only away doesn't count
//! once another has a later backup); `none` when no destination holds a backup of the
//! workspace asked about yet (or there is none), but `warning` when that isn't known
//! ([`LastBackup::NotKnown`]); `warning` when a line of [`warning`] applies; else `ok`.
//!
//! **Whose backup** (Appendix L "The status line"): "Backed up <when>" and "Not backed up for
//! <n> days" are of the newest backup of the workspace asked about, on any destination
//! ([`Known::workspace_ok`]), so a workspace never backed up reads `none` while another is
//! backed up. Each destination's own `last_ok`, and the drive-level lines (a failed check, a
//! drive not seen), stay whatever workspace its runs backed up. A listed drive whose entry in
//! `suite.toml` isn't valid counts with its last backup only ([`LastBackup`]): it is no destination
//! of the answer. Two more lines are of it: that the last backup isn't known, and that no backup can
//! run while no other drive is listed.
//!
//! **A failed check** is read from what runs learned ([`Learned::check_failed`] and its
//! message), not only from the newest run's `failed_step`: a later run whose second pass, or
//! retention, failed first records that step instead, and the warning stays until a check
//! passes (Appendix L).
//!
//! **Paths** (Appendix L "Paths"): a partial run's `files_unread` is in the answer only when
//! the caller may see paths (`ui:*` and `cli`), and so is a failed run's `detail`, restic's own
//! text (Appendix L "restic's exit codes"), which no warning line ever holds: a line embeds a
//! run's plain line ([`super::run::plain`]). A caller that gets no detail gets that plain
//! line as the run's `message` too, never one that says "Details below." of a detail it lacks.
//!
//! A drive destination is never off-site: `pending_copies` 0, `monthly_cost` `null`,
//! `protection` "this PC". No line here ever says there is no off-site copy.

use schemars::JsonSchema;
use serde::Serialize;

use super::records::{KIND_DRIVE, LastBackup, Learned, Record, RunOutcome, Step};
use super::restic::End;
use super::run::{Phase, end_line, partial_message, plain};

/// Seven days: a drive not seen, or no backup, for this long is a warning.
pub const WARN_AFTER_SECS: i64 = 7 * 86_400;

/// Thirty days: a drive merely away, used in turn with another whose last backup is under
/// [`WARN_AFTER_SECS`] old warns when it isn't seen for this long.
pub const ROTATED_WARN_AFTER_SECS: i64 = 30 * 86_400;

/// A drive destination's `protection`.
pub const PROTECTION_THIS_PC: &str = "this PC";

/// `backup.status`'s `state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum State {
    None,
    Ok,
    Running,
    Warning,
    Failed,
}

/// The run that is out: the destination it backs up now, its phase and restic's percent in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub destination: String,
    pub phase: Phase,
    pub percent: Option<u8>,
}

/// `backup.status`'s `running`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RunningStatus {
    pub destination: String,
    /// `staging`, `backup`, `second pass`, `retention` or `check`.
    pub phase: String,
    pub percent: Option<u8>,
}

/// `monthly_cost`: *reserved* for the off-site part, always `null` for a drive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct MonthlyCost {
    pub amount: String,
    pub currency: String,
}

/// A destination's `last_run`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LastRunStatus {
    pub at: String,
    pub outcome: RunOutcome,
    pub code: Option<String>,
    pub message: Option<String>,
    /// restic's own text under the message, when it gave any: `ui:*` and `cli` only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub failed_step: Option<Step>,
    pub partial_count: u64,
    /// The files restic couldn't read (at most 100), as token paths: `ui:*` and `cli` only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files_unread: Option<Vec<String>>,
    /// `true` when there were more than are listed: `ui:*` and `cli` only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files_unread_cut: Option<bool>,
}

/// One destination in `backup.status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DestinationStatus {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub seen: bool,
    /// It is merely away ([`super::drive::away`]); with `seen` false too, it is at fault.
    pub away: bool,
    /// It is connected without its backups ([`super::drive::backups_missing`]).
    pub backups_missing: bool,
    /// What its last check found, until a check passes ([`check_problem`]).
    pub check_problem: Option<String>,
    pub last_seen: Option<String>,
    pub last_ok: Option<String>,
    pub last_run: Option<LastRunStatus>,
    pub size_bytes: Option<u64>,
    pub pending_copies: u64,
    pub monthly_cost: Option<MonthlyCost>,
    pub protection: String,
    /// A new drive a stopped core left with its sheet unseen, not yet resolved by this start
    /// (Appendix L "The recovery sheet"): nothing runs to it, lists or restores from it.
    pub checking: bool,
}

/// The `backup.status` answer (Appendix L).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Status {
    pub state: State,
    pub line: String,
    pub destinations: Vec<DestinationStatus>,
    pub running: Option<RunningStatus>,
}

/// What [`status`] knows of one destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub record: Record,
    pub learned: Learned,
    /// Its drive is here now (`drive::find`).
    pub seen: bool,
    /// [`DestinationStatus::away`].
    pub away: bool,
    /// [`DestinationStatus::backups_missing`].
    pub backups_missing: bool,
    /// [`DestinationStatus::checking`].
    pub checking: bool,
    /// When the newest backup of the workspace asked about to it was saved; with no workspace
    /// (a session that has none), its newest backup of any.
    pub workspace_ok: Option<i64>,
}

/// `<when>` (Appendix L "Words"): `secs` ago, in whole units rounded down.
pub fn when(secs: i64) -> String {
    let secs = secs.max(0);
    let (n, unit) = match secs {
        0..60 => return "just now".to_string(),
        60..3_600 => (secs / 60, "minute"),
        3_600..86_400 => (secs / 3_600, "hour"),
        _ => (secs / 86_400, "day"),
    };
    if n == 1 {
        format!("1 {unit} ago")
    } else {
        format!("{n} {unit}s ago")
    }
}

/// The status answer for `known` (in `suite.toml`'s order) at `now` (Unix seconds), with the
/// run `running` that is out, if one is; `damaged`: the last backup to the drives whose entry isn't
/// valid ([`super::records::last_backup`]); `paths`: the caller may see paths (module docs).
pub fn status(
    known: &[Known],
    damaged: LastBackup,
    running: Option<&Running>,
    now: i64,
    paths: bool,
) -> Status {
    let known_ok = known.iter().filter_map(|k| k.workspace_ok);
    let last = known_ok.map(LastBackup::At).fold(damaged, Ord::max);
    let (state, line) = if let Some(r) = running {
        let line = match r.percent {
            Some(n) => format!("Backing up… {n}%"),
            None => "Backing up…".to_string(),
        };
        (State::Running, line)
    } else if known.iter().any(|k| failed(k, known)) {
        (
            State::Failed,
            "Last backup failed: open the Backups panel to see why".to_string(),
        )
    } else {
        match last {
            LastBackup::None => (
                State::None,
                "No backups yet: your work exists only on this disk".to_string(),
            ),
            LastBackup::NotKnown => (
                State::Warning,
                "LILITH can't tell when you last backed up: a backup drive's entry in suite.toml \
                 isn't valid"
                    .to_string(),
            ),
            LastBackup::At(newest_ok) => match warning(known, newest_ok, now) {
                Some(line) => (State::Warning, line),
                None => (State::Ok, format!("Backed up {}", when(now - newest_ok))),
            },
        }
    };
    Status {
        state,
        line,
        destinations: known.iter().map(|k| destination(k, paths)).collect(),
        running: running.map(|r| RunningStatus {
            destination: r.destination.clone(),
            phase: r.phase.as_str().to_string(),
            percent: r.percent,
        }),
    }
}

/// When each destination of `known` but `k` was last backed up to.
fn others_ok<'a>(k: &'a Known, known: &'a [Known]) -> impl Iterator<Item = i64> + 'a {
    known
        .iter()
        .filter(|other| other.record.id != k.record.id)
        .filter_map(|other| other.learned.last_ok)
}

/// Whether `k`'s newest run failed, so that the state is `failed`. One that failed with its drive
/// merely away, as the run recorded it, doesn't count once another drive has a later backup. Where
/// the drive is now says nothing of why the run failed.
fn failed(k: &Known, known: &[Known]) -> bool {
    let Some(run) = &k.learned.last_run else {
        return false;
    };
    // Both times are RFC 3339 in UTC to the second, so their order is the texts'.
    let later = |ok: i64| lil_schema::time::rfc3339(ok) > run.at;
    run.outcome == RunOutcome::Failed && !(run.away && others_ok(k, known).any(later))
}

fn failed_step(k: &Known) -> Option<Step> {
    k.learned.last_run.as_ref().and_then(|r| r.failed_step)
}

/// The newest run's message (its failed step's, when it has one), as its plain line.
fn run_message(k: &Known) -> String {
    k.learned
        .last_run
        .as_ref()
        .and_then(|r| r.message.as_deref())
        .map(|m| plain(m).to_string())
        .unwrap_or_default()
}

/// What the last check of `k` found, as its plain line, from one that failed until one passes,
/// whatever later runs ended with; `None` otherwise.
fn check_problem(k: &Known) -> Option<String> {
    let in_last_run = failed_step(k) == Some(Step::Check);
    if !k.learned.check_failed && !in_last_run {
        return None;
    }
    let found = k.learned.check_message.as_deref();
    Some(
        found
            .map(|m| plain(m).to_string())
            .or_else(|| in_last_run.then(|| run_message(k)))
            .unwrap_or_else(|| end_line(End::Other, &k.record.label)),
    )
}

/// The warning line, the first that applies (Appendix L "Words"), when one does. Every
/// destination holds a backup or none, and none's newest run [`failed`].
fn warning(known: &[Known], newest_ok: i64, now: i64) -> Option<String> {
    for k in known {
        if let Some(message) = check_problem(k) {
            return Some(format!(
                "The last check of {} found a problem: {message}",
                k.record.label
            ));
        }
    }
    // One still checked never held a backup: it has words of its own.
    if let Some(k) = known.iter().find(|k| k.backups_missing && !k.checking) {
        return Some(format!(
            "The backup drive {} is connected, but its backups weren't found",
            k.record.label
        ));
    }
    let unseen_for = |k: &Known| {
        let in_turn = k.away && others_ok(k, known).any(|ok| now - ok < WARN_AFTER_SECS);
        let after = if in_turn {
            ROTATED_WARN_AFTER_SECS
        } else {
            WARN_AFTER_SECS
        };
        let unseen = k.learned.last_ok.is_some()
            && !k.seen
            && !k.backups_missing
            && k.learned.last_seen.is_none_or(|t| now - t >= after);
        unseen.then_some(after / 86_400)
    };
    if let Some(days) = known.iter().find_map(unseen_for) {
        return Some(format!("Backup drive not seen for {days} days"));
    }
    if now - newest_ok >= WARN_AFTER_SECS {
        return Some(format!(
            "Not backed up for {} days",
            (now - newest_ok) / 86_400
        ));
    }
    // The backup is on a drive whose entry isn't valid, as no other is listed.
    if known.is_empty() {
        return Some(format!(
            "Backed up {}, but no backup can run now: a backup drive's entry in suite.toml isn't \
             valid",
            when(now - newest_ok)
        ));
    }
    if let Some(k) = known
        .iter()
        .find(|k| failed_step(k) == Some(Step::SecondPass))
    {
        let ok = k.learned.last_ok.unwrap_or(newest_ok);
        return Some(format!(
            "Backed up {}, but the second pass didn't finish: {}",
            when(now - ok),
            run_message(k)
        ));
    }
    if let Some(run) = known
        .iter()
        .filter_map(|k| k.learned.last_run.as_ref())
        .find(|r| r.outcome == RunOutcome::Partial)
    {
        return Some(partial_message(run.partial_count));
    }
    if let Some(k) = known
        .iter()
        .find(|k| matches!(failed_step(k), Some(Step::Retention | Step::Prune)))
    {
        return Some(format!(
            "Old backups on {} couldn't be removed: {}",
            k.record.label,
            run_message(k)
        ));
    }
    None
}

fn destination(k: &Known, paths: bool) -> DestinationStatus {
    let rfc3339 = |t: Option<i64>| t.map(lil_schema::time::rfc3339);
    DestinationStatus {
        id: k.record.id.clone(),
        kind: KIND_DRIVE.to_string(),
        label: k.record.label.clone(),
        seen: k.seen,
        away: k.away,
        backups_missing: k.backups_missing,
        check_problem: check_problem(k),
        last_seen: rfc3339(k.learned.last_seen),
        last_ok: rfc3339(k.learned.last_ok),
        last_run: k.learned.last_run.as_ref().map(|r| {
            let cut = r.partial_count > r.files_unread.len() as u64;
            LastRunStatus {
                at: r.at.clone(),
                outcome: r.outcome,
                code: r.code.clone(),
                // No detail, so no "Details below." either.
                message: if paths {
                    r.message.clone()
                } else {
                    r.message.as_deref().map(|m| plain(m).to_string())
                },
                detail: paths.then(|| r.detail.clone()).flatten(),
                failed_step: r.failed_step,
                partial_count: r.partial_count,
                files_unread: paths.then(|| r.files_unread.clone()),
                files_unread_cut: (paths && cut).then_some(true),
            }
        }),
        size_bytes: k.learned.size_bytes,
        pending_copies: 0,
        monthly_cost: None,
        protection: PROTECTION_THIS_PC.to_string(),
        checking: k.checking,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::backup::records::LastRun;

    const NOW: i64 = 1_900_000_000;
    const DAY: i64 = 86_400;

    fn known(id: &str, label: &str) -> Known {
        Known {
            record: Record {
                id: id.into(),
                label: label.into(),
                created: "2026-12-19T10:00:00Z".into(),
                repo_id: "5f1e".into(),
                volume_guid: "{aaaaaaaa-0000-0000-0000-000000000001}".into(),
                marker: id.into(),
                path: "LILITH-Backups\\5f1e".into(),
            },
            learned: Learned::default(),
            seen: true,
            away: false,
            backups_missing: false,
            checking: false,
            workspace_ok: None,
        }
    }

    fn run(outcome: RunOutcome) -> LastRun {
        LastRun {
            at: "2026-12-19T10:00:00Z".into(),
            outcome,
            code: None,
            message: None,
            detail: None,
            failed_step: None,
            partial_count: 0,
            files_unread: Vec::new(),
            away: false,
        }
    }

    /// A destination backed up `ago` seconds before [`NOW`], the workspace asked about with it,
    /// seen now, its run `ok`.
    fn backed_up(id: &str, label: &str, ago: i64) -> Known {
        let mut k = known(id, label);
        k.learned.last_ok = Some(NOW - ago);
        k.workspace_ok = Some(NOW - ago);
        k.learned.last_seen = Some(NOW - ago);
        k.learned.last_run = Some(run(RunOutcome::Ok));
        k
    }

    fn line(known: &[Known]) -> (State, String) {
        let s = status(known, LastBackup::None, None, NOW, true);
        (s.state, s.line)
    }

    #[test] // spec: APP-134
    fn when_is_in_whole_units_rounded_down() {
        for (secs, words) in [
            (0, "just now"),
            (59, "just now"),
            (60, "1 minute ago"),
            (119, "1 minute ago"),
            (120, "2 minutes ago"),
            (3_599, "59 minutes ago"),
            (3_600, "1 hour ago"),
            (7_200, "2 hours ago"),
            (86_399, "23 hours ago"),
            (86_400, "1 day ago"),
            (9 * 86_400 + 5, "9 days ago"),
            (-5, "just now"),
        ] {
            assert_eq!(when(secs), words, "{secs}");
        }
    }

    /// `none` with no destination and with no backup yet; `ok` with the newest backup's age.
    #[test] // spec: APP-134, OPS-084
    fn none_then_ok_with_the_age() {
        let none = (
            State::None,
            "No backups yet: your work exists only on this disk".to_string(),
        );
        assert_eq!(line(&[]), none);
        assert_eq!(line(&[known("dst_aaaaaaaa", "Blue")]), none);
        let older = backed_up("dst_aaaaaaaa", "Blue", 3 * DAY);
        let newer = backed_up("dst_bbbbbbbb", "Red", 2 * 3_600 + 10);
        assert_eq!(
            line(&[older, newer]),
            (State::Ok, "Backed up 2 hours ago".to_string())
        );
    }

    /// The line is the workspace's: a drive backed up just now, but of another workspace,
    /// leaves this one `none`; this one's older backup on the other drive is its age, and so is
    /// its 7-day warning. The drive's own last backup stays in its entry.
    #[test] // spec: APP-134, OPS-084
    fn the_line_is_of_the_workspace_asked_about() {
        let mut other = backed_up("dst_aaaaaaaa", "Blue", 60);
        other.workspace_ok = None;
        let s = status(
            std::slice::from_ref(&other),
            LastBackup::None,
            None,
            NOW,
            false,
        );
        assert_eq!(
            (s.state, s.line.as_str()),
            (
                State::None,
                "No backups yet: your work exists only on this disk"
            )
        );
        assert_eq!(
            s.destinations[0].last_ok.as_deref(),
            Some(lil_schema::time::rfc3339(NOW - 60).as_str())
        );
        let ours = backed_up("dst_bbbbbbbb", "Red", 3 * DAY);
        assert_eq!(
            line(&[other.clone(), ours]),
            (State::Ok, "Backed up 3 days ago".to_string())
        );
        let old = backed_up("dst_bbbbbbbb", "Red", 8 * DAY);
        assert_eq!(
            line(&[other, old]),
            (State::Warning, "Not backed up for 8 days".to_string())
        );
    }

    /// `running` comes first, with restic's percent when there is one.
    #[test] // spec: APP-134
    fn a_run_that_is_out_is_running() {
        let mut failed = backed_up("dst_aaaaaaaa", "Blue", DAY);
        failed.learned.last_run = Some(run(RunOutcome::Failed));
        let mut r = Running {
            destination: "dst_aaaaaaaa".into(),
            phase: Phase::SecondPass,
            percent: Some(42),
        };
        let s = status(
            std::slice::from_ref(&failed),
            LastBackup::NotKnown,
            Some(&r),
            NOW,
            false,
        );
        assert_eq!(
            (s.state, s.line.as_str()),
            (State::Running, "Backing up… 42%")
        );
        assert_eq!(
            serde_json::to_value(&s.running).unwrap(),
            json!({"destination": "dst_aaaaaaaa", "phase": "second pass", "percent": 42})
        );
        r.percent = None;
        let s = status(&[failed], LastBackup::None, Some(&r), NOW, false);
        assert_eq!(s.line, "Backing up…");
    }

    /// `failed` when any destination's newest run failed, before every warning.
    #[test] // spec: APP-134
    fn a_failed_newest_run_is_failed() {
        let ok = backed_up("dst_aaaaaaaa", "Blue", 20 * DAY);
        let mut failed = backed_up("dst_bbbbbbbb", "Red", DAY);
        failed.learned.last_run = Some(LastRun {
            code: Some("backup.tool".into()),
            ..run(RunOutcome::Failed)
        });
        let first = (
            State::Failed,
            "Last backup failed: open the Backups panel to see why".to_string(),
        );
        assert_eq!(line(&[ok, failed.clone()]), first);
        failed.workspace_ok = None;
        let s = status(&[failed], LastBackup::NotKnown, None, NOW, true);
        assert_eq!((s.state, s.line), first);
    }

    /// Seven days without a backup, and a drive that holds backups not seen for seven days, are
    /// warnings; six days are not.
    #[test] // spec: OPS-085, APP-134
    fn seven_days_without_a_backup_or_the_drive_is_a_warning() {
        assert_eq!(
            line(&[backed_up("dst_aaaaaaaa", "Blue", 6 * DAY)]).0,
            State::Ok
        );
        assert_eq!(
            line(&[backed_up("dst_aaaaaaaa", "Blue", 7 * DAY)]),
            (State::Warning, "Not backed up for 7 days".to_string())
        );
        let mut unseen = backed_up("dst_aaaaaaaa", "Blue", DAY);
        unseen.seen = false;
        unseen.learned.last_seen = Some(NOW - 7 * DAY);
        assert_eq!(
            line(std::slice::from_ref(&unseen)),
            (
                State::Warning,
                "Backup drive not seen for 7 days".to_string()
            )
        );
        // Seen six days ago, or here now: no warning.
        unseen.learned.last_seen = Some(NOW - 6 * DAY);
        assert_eq!(line(&[unseen]).0, State::Ok);
        // A drive that holds no backup isn't warned about.
        let other = backed_up("dst_bbbbbbbb", "Red", DAY);
        let mut empty = known("dst_cccccccc", "Green");
        empty.seen = false;
        assert_eq!(line(&[other, empty]).0, State::Ok);
    }

    /// A connected drive whose backups weren't found is a warning at once, whether or not it holds a
    /// backup, and is never called not seen. `running`, `none`, `failed` and a failed check come
    /// first; one still being checked, which never held a backup, doesn't count.
    #[test] // spec: OPS-051, OPS-085, APP-134
    fn a_connected_drive_without_its_backups_is_a_warning_at_once() {
        let gone = |k: Known| Known {
            seen: false,
            backups_missing: true,
            ..k
        };
        let words = "The backup drive Blue is connected, but its backups weren't found";
        let warns = (State::Warning, words.to_string());
        let mut blue = gone(backed_up("dst_aaaaaaaa", "Blue", DAY));
        let red = || backed_up("dst_bbbbbbbb", "Red", DAY);
        for last_seen in [Some(NOW), Some(NOW - 40 * DAY), None] {
            blue.learned.last_seen = last_seen;
            assert_eq!(line(std::slice::from_ref(&blue)), warns);
            assert_eq!(line(&[red(), blue.clone()]), warns);
        }
        let mut empty = gone(known("dst_aaaaaaaa", "Blue"));
        assert_eq!(line(std::slice::from_ref(&empty)).0, State::None);
        assert_eq!(line(&[red(), empty.clone()]), warns);
        empty.checking = true;
        assert_eq!(line(&[red(), empty]).0, State::Ok);

        let running = Running {
            destination: "dst_aaaaaaaa".into(),
            phase: Phase::Backup,
            percent: None,
        };
        let s = status(
            std::slice::from_ref(&blue),
            LastBackup::None,
            Some(&running),
            NOW,
            true,
        );
        assert_eq!(s.state, State::Running);
        let mut checked = blue.clone();
        checked.learned.check_failed = true;
        checked.learned.check_message = Some("Some backup data on Blue is damaged.".into());
        assert_eq!(
            line(&[checked]).1,
            "The last check of Blue found a problem: Some backup data on Blue is damaged."
        );
        blue.learned.last_run = Some(run(RunOutcome::Failed));
        assert_eq!(line(&[blue]).0, State::Failed);
    }

    /// Two drives used in turn: while one's last backup is under 7 days old, the other may be
    /// away for 30 days; once it is 7 days old, 7 days again.
    #[test] // spec: OPS-085, APP-134
    fn a_drive_used_in_turn_may_be_away_for_30_days() {
        let away = |days: i64| {
            let mut k = backed_up("dst_aaaaaaaa", "Blue", days * DAY);
            k.seen = false;
            k.away = true;
            k
        };
        let other = |ago: i64| backed_up("dst_bbbbbbbb", "Red", ago);
        let warns = |line: &str| (State::Warning, line.to_string());
        let ok = (State::Ok, "Backed up 6 days ago".to_string());
        assert_eq!(line(&[away(8), other(7 * DAY - 1)]), ok);
        assert_eq!(line(&[away(29), other(7 * DAY - 1)]), ok);
        for both in [[away(30), other(DAY)], [other(DAY), away(30)]] {
            assert_eq!(line(&both), warns("Backup drive not seen for 30 days"));
        }
        assert_eq!(
            line(&[away(8), other(7 * DAY)]),
            warns("Backup drive not seen for 7 days")
        );
        // One at fault, not merely away, has 7 days whatever the other holds.
        let mut fault = away(8);
        fault.away = false;
        assert_eq!(
            line(&[fault, other(DAY)]),
            warns("Backup drive not seen for 7 days")
        );
    }

    /// A run whose drive was merely away leaves the state `failed` until another drive has a later
    /// backup. Any other failure, one with the same code too, stays `failed` whatever another drive
    /// got. Where the drive is now changes neither.
    #[test] // spec: APP-134, OPS-085
    fn a_drive_that_was_away_is_no_failure_once_another_has_a_later_backup() {
        let mut away = backed_up("dst_aaaaaaaa", "Blue", 3 * DAY);
        away.seen = false;
        away.away = true;
        away.learned.last_run = Some(LastRun {
            at: lil_schema::time::rfc3339(NOW - DAY),
            code: Some("backup.destination_missing".into()),
            away: true,
            ..run(RunOutcome::Failed)
        });
        let other = |ago: i64| backed_up("dst_bbbbbbbb", "Red", ago);
        assert_eq!(line(std::slice::from_ref(&away)).0, State::Failed);
        assert_eq!(line(&[away.clone(), other(DAY)]).0, State::Failed);
        assert_eq!(
            line(&[away.clone(), other(DAY - 1)]),
            (State::Ok, "Backed up 23 hours ago".to_string())
        );
        // Here, merely away and at fault now: only what the run recorded counts.
        for (seen, now_away) in [(true, false), (false, true), (false, false)] {
            (away.seen, away.away) = (seen, now_away);
            for (then_away, state) in [(true, State::Ok), (false, State::Failed)] {
                away.learned.last_run.as_mut().unwrap().away = then_away;
                assert_eq!(line(&[away.clone(), other(60)]).0, state);
                assert_eq!(line(&[other(60), away.clone()]).0, state);
            }
        }
    }

    /// The age in days: `ok` says it, and past seven days the warning counts whole days, rounded
    /// down. A drive that holds backups and was never recorded as seen warns too; a failed
    /// retention warns as a failed prune does.
    #[test] // spec: OPS-085, APP-134
    fn the_age_in_days_and_the_other_warning_steps() {
        assert_eq!(
            line(&[backed_up("dst_aaaaaaaa", "Blue", 3 * DAY + 5 * 3_600)]),
            (State::Ok, "Backed up 3 days ago".to_string())
        );
        assert_eq!(
            line(&[backed_up("dst_aaaaaaaa", "Blue", 9 * DAY + 23 * 3_600)]),
            (State::Warning, "Not backed up for 9 days".to_string())
        );
        let mut unseen = backed_up("dst_aaaaaaaa", "Blue", DAY);
        unseen.seen = false;
        unseen.learned.last_seen = None;
        assert_eq!(
            line(&[unseen]),
            (
                State::Warning,
                "Backup drive not seen for 7 days".to_string()
            )
        );
        let mut retention = backed_up("dst_aaaaaaaa", "Blue", DAY);
        retention.learned.last_run = Some(LastRun {
            message: Some(
                "The backups on Blue are locked: another backup tool may be using them. Close \
                 it, then try again. Details below."
                    .into(),
            ),
            detail: Some("repository is already locked".into()),
            failed_step: Some(Step::Retention),
            ..run(RunOutcome::Ok)
        });
        assert_eq!(
            line(&[retention]),
            (
                State::Warning,
                "Old backups on Blue couldn't be removed: The backups on Blue are locked: \
                 another backup tool may be using them. Close it, then try again."
                    .to_string()
            )
        );
    }

    /// A failed check warns first, with its own message, even when a later run's earlier
    /// failed step took `failed_step` (first-step-wins masks it).
    #[test] // spec: OPS-080, OPS-081, APP-134
    fn a_failed_check_warns_even_when_masked() {
        let mut k = backed_up("dst_aaaaaaaa", "Blue", 8 * DAY);
        k.learned.last_run = Some(LastRun {
            code: Some("backup.tool".into()),
            message: Some("The backup tool stopped with an error. Details below.".into()),
            detail: Some("Fatal: it broke".into()),
            failed_step: Some(Step::SecondPass),
            ..run(RunOutcome::Ok)
        });
        k.learned.check_failed = true;
        k.learned.check_message = Some("Some backup data on Blue is damaged.".into());
        assert_eq!(
            line(std::slice::from_ref(&k)),
            (
                State::Warning,
                "The last check of Blue found a problem: Some backup data on Blue is damaged."
                    .to_string()
            )
        );
        // Unmasked, the run's own message.
        k.learned.check_failed = false;
        k.learned.check_message = None;
        k.learned.last_run = Some(LastRun {
            code: Some("backup.tool".into()),
            message: Some("Some backup data on Blue is damaged. Details below.".into()),
            detail: Some("Fatal: repository contains errors".into()),
            failed_step: Some(Step::Check),
            ..run(RunOutcome::Ok)
        });
        assert_eq!(
            line(std::slice::from_ref(&k)).1,
            "The last check of Blue found a problem: Some backup data on Blue is damaged."
        );
        // A failed check with no message of its own: the plain line for an error.
        k.learned.check_failed = true;
        k.learned.last_run = None;
        assert_eq!(
            line(&[k]).1,
            "The last check of Blue found a problem: The backup tool stopped with an error."
        );
    }

    /// A drive's failed check stays in its entry until a check passes, in the check's own words,
    /// though a later run failed for another reason and the state is `failed`.
    #[test] // spec: OPS-080, APP-133
    fn a_failed_check_stays_with_its_drive_until_one_passes() {
        let problem = |k: &Known| {
            let s = status(std::slice::from_ref(k), LastBackup::None, None, NOW, true);
            (
                s.state,
                json!(s)["destinations"][0]["check_problem"].clone(),
            )
        };
        let mut k = backed_up("dst_aaaaaaaa", "Blue", DAY);
        assert_eq!(problem(&k), (State::Ok, json!(null)));
        k.learned.check_failed = true;
        k.learned.check_message = Some("Some backup data on Blue is damaged.".into());
        k.learned.last_run = Some(LastRun {
            code: Some("backup.tool".into()),
            message: Some("The backup tool stopped with an error. Details below.".into()),
            ..run(RunOutcome::Failed)
        });
        assert_eq!(
            problem(&k),
            (State::Failed, json!("Some backup data on Blue is damaged."))
        );
        k.learned.check_failed = false;
        k.learned.check_message = None;
        assert_eq!(problem(&k), (State::Failed, json!(null)));
    }

    /// The rest of the warnings, in their order: the second pass, a partial run, retention.
    #[test] // spec: OPS-076, OPS-080, APP-134
    fn the_other_warnings_in_their_order() {
        let mut second = backed_up("dst_aaaaaaaa", "Blue", 3 * 3_600);
        second.learned.last_run = Some(LastRun {
            message: Some(crate::backup::run::SECOND_PASS_CANCELLED.into()),
            failed_step: Some(Step::SecondPass),
            ..run(RunOutcome::Ok)
        });
        let mut partial = backed_up("dst_bbbbbbbb", "Red", DAY);
        partial.learned.last_run = Some(LastRun {
            code: Some("backup.partial".into()),
            partial_count: 1,
            files_unread: vec!["<workspace>/a.png".into()],
            ..run(RunOutcome::Partial)
        });
        let mut pruned = backed_up("dst_cccccccc", "Green", DAY);
        pruned.learned.last_run = Some(LastRun {
            message: Some(
                "A disk ran out of space, Green or this PC's. Free some space, then try again. \
                 Details below."
                    .into(),
            ),
            detail: Some("There is not enough space on the disk.".into()),
            failed_step: Some(Step::Prune),
            ..run(RunOutcome::Ok)
        });
        assert_eq!(
            line(&[pruned.clone(), partial.clone(), second]).1,
            "Backed up 3 hours ago, but the second pass didn't finish: The second pass was \
             cancelled; the backup from the first pass is kept."
        );
        assert_eq!(
            line(&[pruned.clone(), partial]).1,
            "Partial backup: 1 file could not be read"
        );
        assert_eq!(
            line(&[pruned]).1,
            "Old backups on Green couldn't be removed: A disk ran out of space, Green or this \
             PC's. Free some space, then try again."
        );
    }

    /// The answer's shape: a drive is "this PC", with no copies or cost; the unread files go
    /// only to a caller that may see paths, cut when there were more.
    #[test] // spec: OPS-084, OPS-090
    fn the_answer_and_its_paths() {
        let mut k = backed_up("dst_aaaaaaaa", "Blue", DAY);
        k.learned.size_bytes = Some(4096);
        k.learned.last_run = Some(LastRun {
            code: Some("backup.partial".into()),
            message: Some(partial_message(150)),
            partial_count: 150,
            files_unread: (0..100).map(|i| format!("<workspace>/f{i}.png")).collect(),
            ..run(RunOutcome::Partial)
        });
        let with = serde_json::to_value(status(
            std::slice::from_ref(&k),
            LastBackup::None,
            None,
            NOW,
            true,
        ))
        .unwrap();
        let d = &with["destinations"][0];
        assert_eq!(d["kind"], "drive");
        assert_eq!(d["seen"], true);
        assert_eq!(d["last_ok"], lil_schema::time::rfc3339(NOW - DAY));
        assert_eq!(d["size_bytes"], 4096);
        assert_eq!(d["pending_copies"], 0);
        assert_eq!(d["monthly_cost"], json!(null));
        assert_eq!(d["protection"], "this PC");
        assert_eq!(d["checking"], false);
        assert_eq!(d["last_run"]["outcome"], "partial");
        assert_eq!(d["last_run"]["files_unread"].as_array().unwrap().len(), 100);
        assert_eq!(d["last_run"]["files_unread_cut"], true);
        assert_eq!(with["running"], json!(null));
        let without =
            serde_json::to_value(status(&[k], LastBackup::None, None, NOW, false)).unwrap();
        let run = without["destinations"][0]["last_run"].as_object().unwrap();
        assert!(!run.contains_key("files_unread") && !run.contains_key("files_unread_cut"));
        assert_eq!(run["partial_count"], 150);
    }

    /// A failed run's `detail`, restic's own text, goes only to a caller that may see
    /// paths, and the status line never holds it.
    #[test] // spec: OPS-076, APP-134
    fn a_runs_detail_goes_only_where_paths_do() {
        let mut k = backed_up("dst_aaaaaaaa", "Blue", DAY);
        k.learned.last_run = Some(LastRun {
            code: Some("backup.tool".into()),
            message: Some("The backup tool stopped with an error. Details below.".into()),
            detail: Some("Fatal: it broke".into()),
            ..run(RunOutcome::Failed)
        });
        let with = serde_json::to_value(status(
            std::slice::from_ref(&k),
            LastBackup::None,
            None,
            NOW,
            true,
        ))
        .unwrap();
        assert_eq!(
            with["destinations"][0]["last_run"]["detail"],
            "Fatal: it broke"
        );
        assert!(!with["line"].as_str().unwrap().contains("broke"));
        let without =
            serde_json::to_value(status(&[k], LastBackup::None, None, NOW, false)).unwrap();
        let run = without["destinations"][0]["last_run"].as_object().unwrap();
        assert!(!run.contains_key("detail"), "{run:?}");
        assert_eq!(run["message"], "The backup tool stopped with an error.");
    }
}
