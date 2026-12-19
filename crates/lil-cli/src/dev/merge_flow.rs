//! The one-click merge flow and the merge gate (QA-036 as amended 2026-10-23, 2026-10-26 and
//! 2026-11-29, QA-033 as amended 2026-10-27, P4a-R38; plan 4a Task 28).
//!
//! **`lil dev merge-flow <PR> --summary <file> --audit <file>`.** An agent may prepare and run it
//! for a PR you approved on its card. It reads what lil itself can check about the PR
//! ([`Facts`]: the head commit, the files, the protected changes, CI on that exact head). Then it
//! waits, with nothing unlocked and nothing asked, until every other required check on that head
//! is green ([`Wait::BeforeAuth`], owner decision 2026-10-27: CI takes longer than a wait with the
//! key unlocked should last), and reads the PR again. A failure, a moved head, a PR that is no
//! longer open, Ctrl+C during the wait or the wait running out asks nothing; from the end of the
//! wait until you have authenticated, Ctrl+C ends lil at once, as it did before (review I-1).
//! Only then does it show
//! you what it read the second time with the agent's summary and the independent audit (a review
//! written by an agent that didn't make the change), and ask for your authentication: Windows
//! Hello first, then the passphrase ([`Authenticator`]). Only after it succeeds does it check
//! again that every other required check on that head is green ([`Wait::Others`]), then post the
//! reviewer App's approval of that head, wait for the guard check, and merge through
//! `lil dev merge`'s checks. Without your authentication nothing is approved or merged
//! ([`merge_flow`]).
//!
//! **An approval is a standing grant for its commit** (review rounds 1 and 2): while it stands,
//! and while the guard check on that commit is green, anyone who can call GitHub's merge API can
//! merge it. So the flow asks for nothing while another required check has already failed
//! ([`failed_check`]), posts the approval only once every other required check is green
//! ([`Wait::Others`]), and any exit after posting that doesn't merge (a CI failure, the wait
//! running out, a moved head, an error, Ctrl+C, a panic) withdraws it again
//! ([`MergeFlowSteps::withdraw_approval`]: the dismissal, then a re-run of the guard check until
//! it reports failure) and says exactly what holds. Closing the console window, a logoff, sleep
//! or a kill can't be caught; then the approval stays until you dismiss it.
//! `lil dev merge <PR>` run on its own is the same flow without the summary and the audit
//! ([`merge_alone`]).
//!
//! **A batch: one authentication for up to [`MAX_BATCH`] PRs** (owner decision 2026-11-29: one
//! authentication per batch). `lil dev merge-flow <PR> <PR>... --dir <folder>` reads each PR's
//! summary and audit from `<folder>/pr-<N>-summary.txt` and `<folder>/pr-<N>-audit.txt`
//! ([`flow_files`]; a missing file refuses before anything is read from GitHub) and runs
//! [`merge_batch`]. Every property above holds for each PR. Before your authentication nothing
//! is unlocked: each PR is read, and one whose required check already failed is left out, alone,
//! with a line saying why; the wait for CI covers the whole batch within the same 100 minutes,
//! and a PR whose check fails there, or whose wait runs out, is left out; every PR still in is
//! read again, and one whose head moved or that is no longer open is left out. Then a PR that
//! changes a file an earlier PR of the batch changes (both paths of a rename count, and letter
//! case doesn't) is left out too: its CI ran on a main without that PR, so it goes in a later
//! batch, after rebasing. A PR that changes [`GUARD_SETTINGS`] (which files are protected, how
//! merges are guarded) is the last of its batch: every PR after it is left out the same way,
//! since once it merges a later PR's protected changes may be more than you were shown. With
//! none left, nothing is asked. You see a header with one line per PR saying how many protected
//! files it changes, then, for each PR in order, its facts, the agent's summary and the audit,
//! each text cut to its share of the batch's cap ([`batch_caps`], every cut said; so `--dir`
//! with one PR cuts a long audit, which the single form shows whole), and authenticate once
//! ([`Authenticator::authenticate_batch`]; the passphrase prompt names the PRs left); the gate
//! holds exactly the `(PR, head)` pairs shown. After that the PRs go one at a time, in order,
//! each through the single flow's last part: the other checks, the approval, the guard check,
//! the merge. At most one approval posted by this batch stands at a time (an approval given
//! earlier with `lil dev approve` still lets its commit merge, as it does without a batch), and
//! the first PR that doesn't merge (GitHub reporting it not mergeable once the PR before it
//! merged included) has its approval withdrawn, a panic too, and stops the batch; the rest are
//! never approved, and each PR's outcome is reported ([`Outcome`]), after a panic too, saying
//! when a withdrawal didn't finish. Ctrl+C before your authentication asks nothing; after it, it
//! stops the PR in progress through the same withdrawal. The key stays unlocked for the whole
//! batch: typically about one guard re-run (4 to 5 minutes) per PR, and at worst about an hour
//! per PR (the other checks' 20-minute wait, the guard's 20, a withdrawal's 20). It is dropped as
//! soon as the last PR is done or the batch stops.
//!
//! **Every merge asks for your authentication, and GitHub enforces it** (owner decision
//! 2026-10-26): whoever runs it and whether or not the PR touches protected files, the approval
//! is posted only after you authenticated, and the protected-test check, which the ruleset on
//! `main` requires, fails on a PR whose head the reviewer App hasn't approved (QA-021). The App's
//! key is unlocked only by your authentication, so the agent token alone can't merge. The merge
//! itself is let through only for the PR and the exact head you authenticated for, or in a
//! batch for the PRs and heads you were shown ([`Authenticated`], which only the flow can make).
//!
//! This module needs no GitHub and no git: the steps that do are behind [`MergeFlowSteps`] (the
//! real ones are `reviewer.rs`'s), so `tests/reviewer_hello.rs` compiles it on its own.

use super::reviewer_hello::{Authenticator, quoted};
use anyhow::{Context as _, Result, anyhow, bail};
use std::cell::Cell;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// The check the approval turns green (`ci-guard.yml`'s job name). A failure of any other
/// required check refuses the merge before you are asked anything.
pub const GUARD_CHECK: &str = "protected-test-check";

/// What the audit slot says when `lil dev merge` runs on its own.
pub const NO_AUDIT: &str =
    "(none: `lil dev merge` was run on its own; `lil dev merge-flow` adds an independent audit)";

/// What lil itself checked about the PR, shown above the agent's summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    pub pr: u64,
    /// The PR's title, its author's login, its base branch and its head branch, as GitHub
    /// reports them (shown only).
    pub title: String,
    pub author: String,
    pub base_ref: String,
    pub head_ref: String,
    /// The PR's head commit everything was checked on.
    pub head: String,
    /// The files the PR changes against `origin/main`.
    pub files: Vec<String>,
    /// One plain line per protected change; empty when none.
    pub protected: Vec<String>,
    /// Each required CI check on `head`, with its state.
    pub checks: Vec<(String, String)>,
    /// Whether the reviewer App already approved `head` (shown only: every merge posts the
    /// approval again).
    pub already_approved: bool,
    /// One line per bug-fix commit of the PR that lacks its regression test or detector (plan
    /// DF's bug-fix check, PDF-R2); empty when none does.
    pub bug_fixes: Vec<String>,
}

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

/// The facts as you read them.
pub fn render_facts(facts: &Facts) -> String {
    let given = |s: &str| {
        if s.is_empty() {
            "(not given)".to_string()
        } else {
            s.to_string()
        }
    };
    let mut out = format!(
        "PR #{}: {}\nAuthor: {}\nInto {} from {}, at {} (head commit {})\n",
        facts.pr,
        given(&facts.title),
        given(&facts.author),
        given(&facts.base_ref),
        given(&facts.head_ref),
        short(&facts.head),
        facts.head
    );
    let _ = writeln!(out, "Files changed ({}):", facts.files.len());
    for f in &facts.files {
        let _ = writeln!(out, "  {f}");
    }
    if facts.protected.is_empty() {
        out.push_str("Protected files: none changed.\n");
    } else {
        out.push_str("Protected changes:\n");
        for p in &facts.protected {
            let _ = writeln!(out, "  {p}");
        }
    }
    let _ = writeln!(
        out,
        "Merging first posts the reviewer App's approval of {}: protected-test-check needs it on every PR.",
        short(&facts.head)
    );
    if facts.already_approved {
        out.push_str("  (the reviewer App already approved this commit)\n");
    }
    let _ = writeln!(out, "CI on {}:", short(&facts.head));
    for (name, state) in &facts.checks {
        let _ = writeln!(out, "  {name}: {state}");
    }
    out
}

/// The merge a [`MergeGate`] is asked about: the PR, the head commit every condition was
/// checked on, and what is shown of it (the title and author as GitHub reports them, escaped by
/// the caller; the configured base branch).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MergeSubject<'a> {
    pub pr: u64,
    pub head: &'a str,
    pub title: &'a str,
    pub author: &'a str,
    pub base_branch: &'a str,
}

/// A merge's authentication: [`MergeGate::authorize`] runs after every other merge condition
/// held and just before GitHub is asked to merge. An error refuses the merge.
pub trait MergeGate {
    fn authorize(&self, subject: &MergeSubject) -> std::result::Result<(), String>;
}

/// The flow's authentication, already given for exactly the PRs and heads you were shown: one
/// for [`merge_flow`] and [`merge_alone`], each PR of the batch for [`merge_batch`]. Only the
/// flow makes one, after you authenticated.
pub struct Authenticated {
    /// The `(PR, head)` pairs you were shown, in order.
    shown: Vec<(u64, String)>,
}

impl MergeGate for Authenticated {
    fn authorize(&self, s: &MergeSubject) -> std::result::Result<(), String> {
        let (pr, head) = (s.pr, s.head);
        if self.shown.iter().any(|(p, h)| *p == pr && h == head) {
            Ok(())
        } else {
            let shown: Vec<String> = self
                .shown
                .iter()
                .map(|(p, h)| format!("PR #{p} at {}", short(h)))
                .collect();
            Err(format!(
                "you authenticated {}, not PR #{pr} at {}; nothing was merged",
                shown.join(", "),
                short(head)
            ))
        }
    }
}

/// The flow's steps that touch git and GitHub. The real ones are in `reviewer.rs`.
pub trait MergeFlowSteps {
    /// Reads the PR (read-only; nothing is posted or changed).
    fn facts(&self) -> Result<Facts>;
    /// Posts the reviewer App's approval of `facts.head`, signed with the unlocked key, on
    /// every merge. `true` when GitHub accepted a re-run of the guard check, which then turns
    /// green.
    fn post_approval(&self, pem: &[u8], facts: &Facts) -> Result<bool>;
    /// Waits for required CI checks on `facts.head` to pass ([`Wait`]). Any failure ends the
    /// wait at once, except a failed guard check while its re-run was asked for.
    fn wait_for_checks(&self, facts: &Facts, wait: Wait) -> Result<()>;
    /// Merges through `lil dev merge`'s checks, which ask `gate` last.
    fn merge(&self, gate: &dyn MergeGate) -> Result<String>;
    /// Withdraws the reviewer App's approval of `facts.head`, signed with the unlocked key: the
    /// flow stopped without merging after it may have posted it. `Ok` is lil's line saying
    /// exactly what holds now (withdrawn and the guard check red, withdrawn but the check not
    /// red yet, or nothing to withdraw); `Err` when the approval may still stand.
    fn withdraw_approval(&self, pem: &[u8], facts: &Facts) -> Result<String>;
    /// Whether Ctrl+C came while lil was catching it. The flow looks right before it asks for
    /// your authentication.
    fn interrupted(&self) -> bool;
    /// The batch's waits before your authentication are over, whether the last one passed or
    /// stopped (a dropped PR): from here until you have authenticated, Ctrl+C ends lil at once
    /// (review I-1). The single flow doesn't call it: a wait that passed has already released
    /// Ctrl+C, and one that stopped ends the flow.
    fn waits_before_auth_over(&self);
}

/// Which checks [`MergeFlowSteps::wait_for_checks`] waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// Every required check but [`GUARD_CHECK`], before you are asked for your authentication
    /// (owner decision 2026-10-27). Nothing is unlocked or asked yet, so this wait may last
    /// longer than the ones after it.
    BeforeAuth,
    /// Every required check but [`GUARD_CHECK`], after your authentication and before the
    /// approval is posted.
    Others,
    /// [`GUARD_CHECK`] after the approval; `rerun` when its re-run was asked for, so a failed
    /// run is waited on.
    Guard { rerun: bool },
}

/// How a failed check reads while a newer run of its workflow is in progress on the same commit
/// (ci-time review I-1): pending, never failed or passed.
pub const PENDING_NEWER_RUN: &str = "pending (a newer run is in progress)";

/// The first required check other than [`GUARD_CHECK`] that already finished as anything but
/// success, with its state. Pending and not yet reported checks may still pass.
pub fn failed_check(facts: &Facts) -> Option<(&str, &str)> {
    facts
        .checks
        .iter()
        .find(|(name, state)| {
            name != GUARD_CHECK
                && !matches!(
                    state.as_str(),
                    "success" | "pending" | "missing" | PENDING_NEWER_RUN
                )
        })
        .map(|(n, s)| (n.as_str(), s.as_str()))
}

/// Stops the flow, asking nothing, when another required check already failed on the head
/// (review round 1, I-3), or when a bug fix of the PR lacks its regression test or detector
/// (plan DF's bug-fix check, PDF-R2).
fn refuse_failed(facts: &Facts) -> Result<()> {
    if let Some((name, state)) = failed_check(facts) {
        bail!(
            "CI check {name} finished as {state} on {}; nothing was asked, approved or merged. Fix it, then run the merge again",
            short(&facts.head)
        );
    }
    if !facts.bug_fixes.is_empty() {
        bail!(
            "a bug fix in PR #{} lacks its regression test or detector; nothing was asked, approved or merged. Add to each commit message a line `Regression-test: <test name>` and a line `Detector: <id>` or `No-detector: <reason>` (`lil dev fix-check --range origin/main..{}` lists them), then run the merge again. One line per commit:\n{}",
            facts.pr,
            short(&facts.head),
            facts.bug_fixes.join("\n")
        );
    }
    Ok(())
}

/// Whether every required check other than [`GUARD_CHECK`] is green: only then are you asked.
fn others_green(facts: &Facts) -> bool {
    facts
        .checks
        .iter()
        .all(|(name, state)| name == GUARD_CHECK || state == "success")
}

/// What the flow says when the PR's head moved while it waited for CI, before you were asked.
/// `with_summary` for `lil dev merge-flow`, whose summary and audit were for the old head.
pub fn moved_while_waiting(pr: u64, from: &str, to: &str, with_summary: bool) -> String {
    let read = if with_summary {
        format!("; the summary and audit were for {}", short(from))
    } else {
        String::new()
    };
    format!(
        "PR #{pr} moved from {} to {} while waiting for CI{read}; nothing was asked, approved or merged",
        short(from),
        short(to)
    )
}

/// How many lines of the agent's summary are shown (re-review m3): a long one mustn't bury the
/// independent audit below it.
pub const SUMMARY_LINES: usize = 60;

/// How many characters of the agent's summary are shown (re-review 2 n1): the window wraps long
/// lines, so one long line could bury the audit too.
pub const SUMMARY_CHARS: usize = 4_000;

/// The part of `text` that is shown: at most `max_lines` lines and `max_chars` characters (the
/// newlines between the lines don't count). When anything was cut, also lil's own line saying
/// so, to be shown after the quoted text, never inside it.
pub fn capped(text: &str, max_lines: usize, max_chars: usize) -> (String, Option<String>) {
    let (kept, rest) = cut(text, max_lines, max_chars);
    let note = rest.map(|rest| cut_note("the agent's summary", rest, "the --summary file"));
    (kept, note)
}

/// [`capped`]'s cut: the part shown, and how many characters were not, when any were.
fn cut(text: &str, max_lines: usize, max_chars: usize) -> (String, Option<usize>) {
    let text = text.trim_end();
    let mut kept = String::new();
    let mut chars = 0;
    let mut end = 0;
    'lines: for (i, line) in text.lines().enumerate() {
        if i == max_lines {
            break;
        }
        if i > 0 {
            kept.push('\n');
        }
        for c in line.chars() {
            if chars == max_chars {
                break 'lines;
            }
            kept.push(c);
            chars += 1;
        }
        end = i + 1;
    }
    let all: usize = text.lines().map(|l| l.chars().count()).sum();
    if chars == all && end == text.lines().count() {
        return (kept, None);
    }
    (kept, Some(all - chars))
}

/// lil's own line saying that `rest` characters of `what` were cut, and where the whole text is.
fn cut_note(what: &str, rest: usize, whole_in: &str) -> String {
    let s = if rest == 1 { "" } else { "s" };
    format!(
        "(lil cut {what} here: {rest} more character{s} not shown. The whole text is in {whole_in}.)"
    )
}

/// The flow: the facts, the wait for CI with nothing unlocked, the facts again, then your
/// authentication with those facts, the summary and the audit shown first, then (only after it
/// succeeded) the reviewer App's approval of the shown head, CI, and the merge of that head.
/// Returns the merge commit.
pub fn merge_flow(
    summary: &str,
    audit: &str,
    steps: &dyn MergeFlowSteps,
    auth: &dyn Authenticator,
) -> Result<String> {
    flow(Some(summary), audit, steps, auth)
}

/// `lil dev merge <PR>` run on its own: the flow with no agent summary and no audit
/// ([`NO_AUDIT`]). It asks for your authentication on every merge, protected files or not.
pub fn merge_alone(steps: &dyn MergeFlowSteps, auth: &dyn Authenticator) -> Result<String> {
    flow(None, NO_AUDIT, steps, auth)
}

fn flow(
    summary: Option<&str>,
    audit: &str,
    steps: &dyn MergeFlowSteps,
    auth: &dyn Authenticator,
) -> Result<String> {
    let first = steps.facts()?;
    // An approval is a standing grant for that commit (review round 1, I-3): it is posted only
    // when the merge can follow, so a failed check stops the flow before you are asked.
    refuse_failed(&first)?;
    // Owner decision 2026-10-27: CI takes longer than the wait with the key unlocked should
    // last, so the flow waits for it first, with nothing unlocked and nothing asked.
    // The read the wait goes on from: its checks are the ones still not green.
    let mut seen = first.clone();
    let facts = loop {
        steps.wait_for_checks(&seen, Wait::BeforeAuth)?;
        // What you are shown and authenticate is read again now, CI green.
        let again = steps.facts().with_context(|| {
            format!(
                "PR #{} was read again after the wait for CI, and nothing was asked",
                first.pr
            )
        })?;
        if again.head != first.head {
            bail!(
                "{}",
                moved_while_waiting(first.pr, &first.head, &again.head, summary.is_some())
            );
        }
        refuse_failed(&again)?;
        if others_green(&again) {
            break again;
        }
        // A check went back to pending or unreported since the wait (a green run re-run, say):
        // wait again, within what is left of the same budget (review M-5).
        seen = again;
    };
    let mut shown = render_facts(&facts);
    match summary {
        Some(summary) => {
            let (kept, cut) = capped(summary, SUMMARY_LINES, SUMMARY_CHARS);
            let _ = write!(
                shown,
                "\nSummary of the change (written by the agent that ran the flow):\n{}",
                quoted(&kept)
            );
            if let Some(cut) = cut {
                shown.push_str(&cut);
                shown.push('\n');
            }
        }
        None => shown.push_str(
            "\nSummary of the change: (none: `lil dev merge` was run on its own; `lil dev merge-flow` adds the agent's summary)\n",
        ),
    }
    // Review I-1: a Ctrl+C that came after the wait's last look still stops the flow before you
    // are asked (from the end of that wait, Ctrl+C ends lil at once).
    if steps.interrupted() {
        bail!(
            "stopped by Ctrl+C before your authentication; nothing was asked, approved or merged"
        );
    }
    let pem = auth
        .authenticate(&shown, audit)
        .map_err(|e| anyhow!("{e}; nothing was approved or merged"))?;
    let gate = Authenticated {
        shown: vec![(facts.pr, facts.head.clone())],
    };
    // The key stays unlocked until the merge is done or its approval withdrawn, for that one
    // PR; a panic drops it while unwinding.
    let outcome = approve_and_merge(&pem, &facts, steps, &gate, &Cell::new(Approval::NotPosted));
    drop(pem);
    outcome
}

/// How far [`approve_and_merge`] got with the approval, for a batch that a panic stopped
/// (review m-3): what its report can say about the approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Approval {
    /// Not posted: nothing to withdraw.
    NotPosted,
    /// Posted, or being posted, and no line about it printed yet: it may stand.
    MayStand,
    /// Posted, and a line saying what holds of it was printed.
    Told,
}

/// After your authentication, one PR: every other required check green, then the reviewer App's
/// approval of `facts.head`, the guard check and the merge through `gate`. Returns the merge
/// commit. Any exit after the post that doesn't merge withdraws the approval again; a panic
/// does too, and then goes on. `approval` says how far it got, for a panic's report.
fn approve_and_merge(
    pem: &[u8],
    facts: &Facts,
    steps: &dyn MergeFlowSteps,
    gate: &Authenticated,
    approval: &Cell<Approval>,
) -> Result<String> {
    // The approval comes at the last moment (review round 2, I-2): every other required check
    // must be green first, so a failure or the wait running out here posts nothing.
    steps.wait_for_checks(facts, Wait::Others)?;
    // Every merge, protected files or not (owner decision 2026-10-26): the protected-test check
    // passes only once the App approved this exact head. From here on, any exit that doesn't
    // merge withdraws the approval again, a panic included (review round 2, M-1); otherwise that
    // commit could be merged later, by anyone who can call the merge API, without you.
    approval.set(Approval::MayStand);
    let posted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let guard_rerun = steps.post_approval(pem, facts)?;
        steps.wait_for_checks(facts, Wait::Guard { rerun: guard_rerun })?;
        steps.merge(gate)
    }));
    match posted {
        Ok(Ok(merge_sha)) => Ok(merge_sha),
        Ok(Err(e)) => Err(anyhow!(
            "{e:#}; {}",
            withdrawn(steps.withdraw_approval(pem, facts), facts)
        )),
        Err(panic) => {
            eprintln!(
                "lil stopped on an internal error after the approval; {}",
                withdrawn(steps.withdraw_approval(pem, facts), facts)
            );
            approval.set(Approval::Told);
            std::panic::resume_unwind(panic);
        }
    }
}

/// What the flow says after a withdrawal: the step's own line, or that the approval may stand.
fn withdrawn(result: Result<String>, facts: &Facts) -> String {
    match result {
        Ok(line) => line,
        Err(w) => format!(
            "the reviewer App's approval of {} could NOT be withdrawn ({w:#}), so it may still stand: anyone who can call GitHub's merge API can merge that commit while protected-test-check is green, and if the PR is closed, reopening it turns the check green again. Don't reopen or merge it without a new authentication. Dismiss the approval on the PR's page, then re-run protected-test-check (the run's page, Re-run all jobs)",
            short(&facts.head)
        ),
    }
}

// ---------------------------------------------------------------------------------------------
// The batch (owner decision 2026-11-29: one authentication per batch).
// ---------------------------------------------------------------------------------------------

/// How many PRs one `lil dev merge-flow --dir` merges at most.
pub const MAX_BATCH: usize = 8;

/// How many characters of the agents' texts a batch shows in all. Each summary and each audit
/// gets an equal share, never more than [`SUMMARY_CHARS`], so a long text can't bury a later
/// PR's facts. lil's own facts are never cut.
pub const BATCH_CHARS: usize = 24_000;

/// The same for lines, each share at most [`SUMMARY_LINES`].
pub const BATCH_LINES: usize = 480;

/// The cap on each summary and each audit in a batch of `n` PRs: `(lines, characters)`.
pub fn batch_caps(n: usize) -> (usize, usize) {
    let sections = 2 * n.max(1);
    (
        SUMMARY_LINES.min(BATCH_LINES / sections),
        SUMMARY_CHARS.min(BATCH_CHARS / sections),
    )
}

/// Where `lil dev merge-flow`'s texts are: each PR, in order, with its summary file and its
/// audit file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowFiles {
    /// `--dir`: the batch flow ([`merge_batch`]), one PR included.
    pub batch: bool,
    pub prs: Vec<(u64, PathBuf, PathBuf)>,
}

/// Why `lil dev merge-flow`'s arguments were refused, before anything is read from GitHub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilesError {
    /// A usage error.
    Usage(String),
    /// A summary or audit file isn't in the `--dir` folder.
    Missing(String),
}

/// `lil dev merge-flow`'s arguments: `<PR> --summary <file> --audit <file>`, or up to
/// [`MAX_BATCH`] different PRs with `--dir <folder>`, which must hold `pr-<N>-summary.txt` and
/// `pr-<N>-audit.txt` for each of them.
pub fn flow_files(
    prs: &[u64],
    summary: Option<&Path>,
    audit: Option<&Path>,
    dir: Option<&Path>,
) -> std::result::Result<FlowFiles, FilesError> {
    let usage = |e: String| Err(FilesError::Usage(e));
    if prs.is_empty() {
        return usage("give the PR number".into());
    }
    let Some(dir) = dir else {
        return match (prs, summary, audit) {
            ([pr], Some(s), Some(a)) => Ok(FlowFiles {
                batch: false,
                prs: vec![(*pr, s.to_path_buf(), a.to_path_buf())],
            }),
            ([_], _, _) => {
                usage("give both --summary <file> and --audit <file>, or --dir <folder>".into())
            }
            _ => usage(format!(
                "{} PRs need --dir <folder>, which holds pr-<N>-summary.txt and pr-<N>-audit.txt for each; --summary and --audit are for one PR",
                prs.len()
            )),
        };
    };
    if summary.is_some() || audit.is_some() {
        return usage(
            "--summary and --audit don't go with --dir: each PR's texts are <folder>/pr-<N>-summary.txt and <folder>/pr-<N>-audit.txt".into(),
        );
    }
    if prs.len() > MAX_BATCH {
        return usage(format!(
            "{} PRs given; one batch merges at most {MAX_BATCH}",
            prs.len()
        ));
    }
    for (i, pr) in prs.iter().enumerate() {
        if prs[..i].contains(pr) {
            return usage(format!("PR #{pr} is given twice"));
        }
    }
    let mut missing = Vec::new();
    let files = prs
        .iter()
        .map(|&pr| {
            let summary = dir.join(format!("pr-{pr}-summary.txt"));
            let audit = dir.join(format!("pr-{pr}-audit.txt"));
            for (what, path) in [("summary", &summary), ("audit", &audit)] {
                if !path.is_file() {
                    missing.push(format!(
                        "PR #{pr}'s {what} file {} isn't there",
                        path.display()
                    ));
                }
            }
            (pr, summary, audit)
        })
        .collect();
    if !missing.is_empty() {
        return Err(FilesError::Missing(format!(
            "{}; nothing was read from GitHub",
            missing.join("; ")
        )));
    }
    Ok(FlowFiles {
        batch: true,
        prs: files,
    })
}

/// One PR of a batch: its number, the agent's summary, the independent audit, and its steps.
pub struct BatchPr<'a> {
    pub pr: u64,
    pub summary: &'a str,
    pub audit: &'a str,
    pub steps: &'a dyn MergeFlowSteps,
}

/// What became of one PR of a batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Left out before your authentication, and why; nothing was asked, approved or merged
    /// for it.
    Dropped(String),
    /// Merged: the merge commit.
    Merged(String),
    /// Not merged, after your authentication, and why, with what holds of its approval. The
    /// batch stopped here.
    Failed(String),
    /// Never approved, and why: the batch stopped before it.
    NotApproved(String),
}

/// What a batch did: each PR's outcome, in the order given, and the panic that stopped it, if
/// one did. The caller tells the outcomes first, then goes on with the panic (review m-3: the
/// report is escaped as every other line of the flow is).
pub struct BatchEnd {
    pub outcomes: Vec<(u64, Outcome)>,
    pub panic: Option<Box<dyn std::any::Any + Send>>,
}

/// The files that decide which files are protected and how a merge is guarded. A PR that
/// changes one is the last PR of its batch (review m-2): once it merges, a later PR's protected
/// changes may be more than you were shown.
pub const GUARD_SETTINGS: [&str; 2] = ["dev/protected-paths.txt", "dev/merge-guard.toml"];

/// lil's line about one PR of a batch.
pub fn outcome_line(pr: u64, outcome: &Outcome) -> String {
    match outcome {
        Outcome::Merged(sha) => format!("PR #{pr}: merged (merge commit {}).", short(sha)),
        Outcome::Failed(why) => format!("PR #{pr}: not merged: {why}"),
        Outcome::NotApproved(why) => format!("PR #{pr}: never approved: {why}"),
        Outcome::Dropped(why) => format!("PR #{pr}: left out of the batch: {why}"),
    }
}

/// Appends `title` and `text`, quoted and cut to `caps`, then lil's line when anything was cut
/// (saying `what` was cut and that the whole text is in `whole_in`). Whether it cut.
fn push_quoted(
    out: &mut String,
    title: &str,
    text: &str,
    (lines, chars): (usize, usize),
    what: &str,
    whole_in: &str,
) -> bool {
    let (kept, rest) = cut(text, lines, chars);
    let _ = write!(out, "\n{title}\n{}", quoted(&kept));
    if let Some(rest) = rest {
        out.push_str(&cut_note(what, rest, whole_in));
        out.push('\n');
    }
    rest.is_some()
}

/// What you read before the batch's one authentication: which PRs it merges and in which order,
/// which were left out and why, what was cut, then for each PR in order its facts, the agent's
/// summary and the independent audit.
fn batch_text(prs: &[BatchPr], last: &[Option<Facts>], outcome: &[Option<Outcome>]) -> String {
    let kept: Vec<usize> = (0..prs.len()).filter(|&i| outcome[i].is_none()).collect();
    let caps = batch_caps(kept.len());
    let mut body = String::new();
    let mut cuts = 0;
    for (k, &i) in kept.iter().enumerate() {
        let (p, facts) = (&prs[i], last[i].as_ref().expect("a kept PR was read"));
        let _ = writeln!(body, "\n=== PR #{} ({} of {}) ===", p.pr, k + 1, kept.len());
        body.push_str(&render_facts(facts));
        let summary_file = format!("pr-{}-summary.txt in the --dir folder", p.pr);
        let audit_file = format!("pr-{}-audit.txt in the --dir folder", p.pr);
        cuts += usize::from(push_quoted(
            &mut body,
            "Summary of the change (written by the agent that ran the flow):",
            p.summary,
            caps,
            "the agent's summary",
            &summary_file,
        ));
        cuts += usize::from(push_quoted(
            &mut body,
            "Independent audit:",
            p.audit,
            caps,
            "the audit",
            &audit_file,
        ));
    }
    let order: Vec<String> = kept.iter().map(|&i| format!("#{}", prs[i].pr)).collect();
    let mut shown = format!(
        "One authentication merges {} PR{}, one at a time, in this order: {}. Each PR's approval is posted only after the PR before it merged, and the batch stops at the first PR that doesn't merge.\n",
        kept.len(),
        if kept.len() == 1 { "" } else { "s" },
        order.join(", ")
    );
    // Audit L-4: which PRs change protected files, from the same lines their facts show, before
    // any PR's section. Never cut.
    for &i in &kept {
        let protected = last[i]
            .as_ref()
            .expect("a kept PR was read")
            .protected
            .len();
        let _ = match protected {
            0 => writeln!(shown, "PR #{}: no protected files changed", prs[i].pr),
            1 => writeln!(shown, "PR #{}: 1 protected file changed", prs[i].pr),
            k => writeln!(shown, "PR #{}: {k} protected files changed", prs[i].pr),
        };
    }
    for (p, o) in prs.iter().zip(outcome) {
        if let Some(o) = o {
            let _ = writeln!(shown, "{}", outcome_line(p.pr, o));
        }
    }
    if cuts > 0 {
        let _ = writeln!(
            shown,
            "lil cut {cuts} of the agents' texts below: in a batch of {}, each summary and each audit shows at most {} lines and {} characters ({BATCH_CHARS} characters in all). Each cut is marked where it was made.",
            kept.len(),
            caps.0,
            caps.1
        );
    }
    shown.push_str(&body);
    shown
}

/// The batch (owner decision 2026-11-29): the single flow's steps for up to [`MAX_BATCH`] PRs
/// with one authentication. Before it nothing is unlocked: every PR is read, waited on and read
/// again, and a PR whose check failed, whose head moved, that is no longer open, that changes
/// a file an earlier PR of the batch changes, or that comes after a PR changing
/// [`GUARD_SETTINGS`] is left out, alone. Then you see every PR that is left, in order, and
/// authenticate once. After that the PRs go one at a time, in order, each through the single
/// flow's last part ([`approve_and_merge`]): at most one approval posted by the batch stands at
/// a time, and the first PR that doesn't merge stops the batch, its approval withdrawn. Returns
/// what became of each PR, in the order given, and a panic that stopped the batch.
pub fn merge_batch(prs: &[BatchPr], auth: &dyn Authenticator) -> BatchEnd {
    let n = prs.len();
    let mut outcome: Vec<Option<Outcome>> = vec![None; n];
    // Ctrl+C is the process's, so any PR's steps can tell.
    let interrupted = || prs.iter().any(|p| p.steps.interrupted());
    let report = |outcome: Vec<Option<Outcome>>, rest: &str| BatchEnd {
        outcomes: prs
            .iter()
            .zip(outcome)
            .map(|(p, o)| (p.pr, o.unwrap_or_else(|| Outcome::NotApproved(rest.into()))))
            .collect(),
        panic: None,
    };
    let ctrl_c =
        "stopped by Ctrl+C before your authentication; nothing was asked, approved or merged";
    let dropped = |e: anyhow::Error| Some(Outcome::Dropped(format!("{e:#}")));

    // The first read. A check that already failed leaves that PR out (review round 1, I-3).
    let mut first: Vec<Option<Facts>> = vec![None; n];
    for (i, p) in prs.iter().enumerate() {
        match p.steps.facts().and_then(|f| refuse_failed(&f).map(|()| f)) {
            Ok(f) => first[i] = Some(f),
            Err(_) if interrupted() => return report(outcome, ctrl_c),
            Err(e) => outcome[i] = dropped(e),
        }
    }

    // The wait for CI, with nothing unlocked and nothing asked (owner decision 2026-10-27),
    // PR by PR within one budget, then every PR still in the batch read again. A PR whose
    // second read isn't green waits again, within what is left (review M-5).
    let mut wait_from = first.clone();
    let mut last: Vec<Option<Facts>> = vec![None; n];
    loop {
        for (i, p) in prs.iter().enumerate() {
            let Some(seen) = wait_from[i].take() else {
                continue;
            };
            if let Err(e) = p.steps.wait_for_checks(&seen, Wait::BeforeAuth) {
                if interrupted() {
                    return report(outcome, ctrl_c);
                }
                outcome[i] = dropped(e);
            }
        }
        let mut again = false;
        for (i, p) in prs.iter().enumerate() {
            if outcome[i].is_some() {
                continue;
            }
            last[i] = None;
            let head = &first[i].as_ref().expect("a PR still in was read").head;
            let read = p.steps.facts().with_context(|| {
                format!(
                    "PR #{} was read again after the wait for CI, and nothing was asked",
                    p.pr
                )
            });
            match read {
                Err(_) if interrupted() => return report(outcome, ctrl_c),
                Err(e) => outcome[i] = dropped(e),
                Ok(f) if f.head != *head => {
                    let moved = moved_while_waiting(p.pr, head, &f.head, true);
                    outcome[i] = Some(Outcome::Dropped(moved));
                }
                Ok(f) => match refuse_failed(&f) {
                    Err(e) => outcome[i] = dropped(e),
                    Ok(()) if others_green(&f) => last[i] = Some(f),
                    Ok(()) => {
                        wait_from[i] = Some(f);
                        again = true;
                    }
                },
            }
        }
        if !again {
            break;
        }
    }
    if let Some(p) = prs.first() {
        p.steps.waits_before_auth_over();
    }

    // A PR that changes a file an earlier PR of the batch changes is left out: its CI ran on a
    // main without that earlier PR. Both paths of a rename count (review I-1). Every PR after
    // one that changes [`GUARD_SETTINGS`] is left out too (review m-2). A PR left out claims no
    // files. Paths are compared in lower case (`str::to_lowercase`, Unicode's, which covers
    // ASCII): paths that differ only in letter case are one file on Windows (audit L-1).
    let mut changed: Vec<(String, &str, u64)> = Vec::new();
    let mut settings: Option<(&str, u64)> = None;
    for (i, p) in prs.iter().enumerate() {
        let Some(facts) = last[i].as_ref().filter(|_| outcome[i].is_none()) else {
            continue;
        };
        if let Some((file, by)) = settings {
            outcome[i] = Some(Outcome::Dropped(format!(
                "PR #{by} earlier in this batch changes {file}, so once it merges this PR's protected changes may be more than you would be shown; merge it in a later batch, after rebasing. Nothing was asked, approved or merged for it"
            )));
            continue;
        }
        let earlier = facts.files.iter().find_map(|f| {
            let folded = f.to_lowercase();
            changed
                .iter()
                .find(|(g, ..)| *g == folded)
                .map(|&(_, theirs, by)| (f.as_str(), theirs, by))
        });
        match earlier {
            Some((file, theirs, by)) => {
                let theirs = if theirs == file {
                    String::new()
                } else {
                    format!(
                        " (as {theirs}: paths that differ only in letter case are one file on Windows)"
                    )
                };
                outcome[i] = Some(Outcome::Dropped(format!(
                    "it changes {file}, which PR #{by} earlier in this batch changes too{theirs}, and its CI ran without PR #{by}; merge it in a later batch, after rebasing. Nothing was asked, approved or merged for it"
                )));
            }
            None => {
                changed.extend(
                    facts
                        .files
                        .iter()
                        .map(|f| (f.to_lowercase(), f.as_str(), p.pr)),
                );
                settings = facts
                    .files
                    .iter()
                    .find(|f| GUARD_SETTINGS.contains(&f.as_str()))
                    .map(|f| (f.as_str(), p.pr));
            }
        }
    }
    let kept: Vec<usize> = (0..n).filter(|&i| outcome[i].is_none()).collect();
    if kept.is_empty() {
        return report(outcome, "");
    }

    // Review I-1: a Ctrl+C that came after the last look still stops the batch before you are
    // asked.
    if interrupted() {
        return report(outcome, ctrl_c);
    }
    let shown = batch_text(prs, &last, &outcome);
    // Review m-1: the passphrase prompt names only the PRs left, as the window does.
    let names: Vec<String> = kept.iter().map(|&i| format!("#{}", prs[i].pr)).collect();
    let what = match names.as_slice() {
        [one] => format!("merge PR {one}"),
        _ => format!("merge PRs {}", names.join(", ")),
    };
    let pem = match auth.authenticate_batch(&what, &shown) {
        Ok(pem) => pem,
        Err(e) => return report(outcome, &format!("{e}; nothing was approved or merged")),
    };
    let gate = Authenticated {
        shown: kept
            .iter()
            .map(|&i| (prs[i].pr, last[i].as_ref().expect("kept").head.clone()))
            .collect(),
    };

    // One PR at a time, in order: the next approval is posted only after the PR before merged
    // or had its approval withdrawn, and the first PR that doesn't merge stops the batch.
    let mut stopped = String::new();
    let mut panicked = None;
    for &i in &kept {
        let (p, facts) = (&prs[i], last[i].as_ref().expect("kept"));
        if interrupted() {
            stopped = format!(
                "stopped by Ctrl+C after your authentication, before PR #{}'s approval was posted; nothing more was approved or merged",
                p.pr
            );
            break;
        }
        let approval = Cell::new(Approval::NotPosted);
        let merged = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            approve_and_merge(&pem, facts, p.steps, &gate, &approval)
        }));
        match merged {
            Ok(Ok(merge_sha)) => outcome[i] = Some(Outcome::Merged(merge_sha)),
            Ok(Err(e)) => {
                outcome[i] = Some(Outcome::Failed(format!("{e:#}")));
                stopped = format!("the batch stopped at PR #{}", p.pr);
                break;
            }
            Err(panic) => {
                // Review m-3: when the withdrawal itself didn't finish, say so, and what to do.
                let why = match approval.get() {
                    Approval::NotPosted => "lil stopped on an internal error before this PR's approval was posted; nothing was approved or merged for it".to_string(),
                    Approval::Told => "lil stopped on an internal error after this PR's approval was posted; the line above says what holds of it".to_string(),
                    Approval::MayStand => format!(
                        "lil stopped on an internal error while withdrawing this PR's approval; {}",
                        withdrawn(Err(anyhow!("lil stopped on an internal error")), facts)
                    ),
                };
                outcome[i] = Some(Outcome::Failed(why));
                stopped = format!("lil stopped on an internal error at PR #{}", p.pr);
                panicked = Some(panic);
                break;
            }
        }
    }
    // The key is dropped as soon as the last PR is done or the batch stopped.
    drop(pem);
    BatchEnd {
        panic: panicked,
        ..report(outcome, &stopped)
    }
}
