//! `lil dev notes land` (QA-096, QA-097; P4e-R11; Appendix K, "Landing a small note"): lands an
//! approved small note onto a local branch, never `main`, and prints only the push.
//!
//! Before it touches anything it makes Task 10's checks, in their order: the checkout's hooks
//! folder, the runner worktree's `commondir`, `gitdir` and `HEAD`, and the checkout's four git
//! files are as the runner recorded them, and `note/<id>` still points at the commit the run
//! proposed. Then, with the runner's pinned git in the runner worktree, it rebases that commit
//! alone (the one commit the run made on the note's build) onto the branch (with `TZ=UTC` and
//! the author date reset), reruns the suites the run's report named, and fast-forwards the local
//! branch to the rebased commit by its id. It never pushes, and leaves the note `approved`: the
//! orchestrator pushes, then marks it `landed`. A failed rebase or suite leaves the branch where
//! it was. It holds the channel's land lock from start to end, so a second `land` is refused.

use std::path::Path;

use serde_json::Value;

use crate::cli::is_plan_branch;
use crate::runner::{
    Checks, REBASE_IN_PROGRESS, RunnerPaths, begin_landing, check_for_land,
    check_git_files_for_land, end_landing, hold_land_lock, is_suite_name, now_utc, pinned_git,
    printed_pins, proposed_commit_for_land, qml_checks, recheck_for_land, record_worktree_head,
    run_check, worktree_env,
};
use crate::{NoteId, Size, State, Store};

/// The branch `land` lands onto when neither `--onto` nor the note names one. When it is
/// missing, `land` makes it from `origin/main`, in the checkout, and never pushes it itself.
pub const DEFAULT_ONTO: &str = "notes";

/// What `land` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Landed {
    /// The local branch it fast-forwarded.
    pub branch: String,
    /// Where that branch was before.
    pub before: String,
    /// The rebased commit the branch now points at.
    pub commit: String,
    /// The one command left for the orchestrator: the push, by commit id.
    pub push: String,
}

/// Whether `land` may move the local branch `name`: a plan branch ([`is_plan_branch`]) or
/// [`DEFAULT_ONTO`]. Never `main`, in any spelling.
pub fn may_land_onto(name: &str) -> bool {
    is_plan_branch(name) || name == DEFAULT_ONTO
}

/// The branch `land` lands onto: `onto` when given, else the note's `plan_branch`, else
/// [`DEFAULT_ONTO`]. A branch named by `--onto` must be one land may land onto
/// ([`may_land_onto`]), and one named by the note a plan branch; `main`, a ref path
/// (`refs/heads/main`, `origin/main`) and anything else is refused.
pub fn onto_branch(onto: Option<&str>, plan_branch: Option<&str>) -> Result<String, String> {
    match (onto, plan_branch) {
        (Some(name), _) if may_land_onto(name) => Ok(name.to_string()),
        (Some(name), _) => Err(format!(
            "lil dev notes land lands only onto a plan branch (plan-<name>: lowercase letters, \
             digits and -) or {DEFAULT_ONTO}, never {name:?}, and never main"
        )),
        (None, Some(name)) if is_plan_branch(name) => Ok(name.to_string()),
        (None, Some(name)) => Err(format!(
            "the note was built on {name:?}, which isn't a plan branch (plan-<name>: lowercase \
             letters, digits and -); land never lands onto main: name the branch with --onto"
        )),
        (None, None) => Ok(DEFAULT_ONTO.to_string()),
    }
}

/// Lands the approved small note `id` onto `onto` ([`onto_branch`]): see the module. `checkout`
/// is the main checkout, `worktree` the runner worktree, and `checks` runs the build and the
/// suites. What it did, or why it refused or stopped; on an error the branch is where it was,
/// unless the message says otherwise.
pub fn land(
    store: &Store,
    id: &NoteId,
    onto: Option<&str>,
    checkout: &Path,
    worktree: &Path,
    checks: &mut dyn Checks,
) -> Result<Landed, String> {
    // One land at a time on a channel, from here to its end.
    let _held = hold_land_lock(
        &RunnerPaths::of(store.dir()),
        "wait for it to end, then land again",
    )?;
    let (note, _) = store.get(id).map_err(|e| e.to_string())?;
    // A branch that isn't one land may land onto is refused before anything else.
    let branch = onto_branch(onto, note.build.plan_branch.as_deref())?;
    // Task 10's checks, in their order, before the marker or any git that changes anything.
    check_git_files_for_land(store, checkout, worktree)?;
    let commit = proposed_commit_for_land(store, checkout, id)?;
    // The worker starts no note from here on.
    let created = begin_landing(store, id, &now_utc())?;
    let landed = check_and_land(store, id, &branch, &commit, checkout, worktree, checks);
    if landed.is_err() && created {
        // Stopped: the landing is over all the same, so the worker goes on.
        let _ = end_landing(store, id);
    }
    landed
}

/// `land` from its marker on: the worktree's checks, the note's state, then the git.
fn check_and_land(
    store: &Store,
    id: &NoteId,
    branch: &str,
    commit: &str,
    checkout: &Path,
    worktree: &Path,
    checks: &mut dyn Checks,
) -> Result<Landed, String> {
    let git_dir = check_for_land(store, checkout, worktree).map_err(|why| {
        // A rebase is finished or dropped by hand; anything else, the worker restores.
        if why.starts_with(REBASE_IN_PROGRESS) {
            return why;
        }
        format!(
            "{why}; land does nothing until the worktree is clean (lil dev notes work restores \
             it on its next note)"
        )
    })?;
    // Read again under the marker: the state is the one land acts on.
    let (note, record) = store.get(id).map_err(|e| e.to_string())?;
    if record.state != State::Approved || record.size != Size::Small {
        return Err(format!(
            "note {id} is a {} note in `{}`; land takes an approved small note, and only the \
             owner approves one, with \"Approve\" in the Point and note panel",
            record.size, record.state
        ));
    }
    let suites = report_suites(store, id);
    if let Some(bad) = suites.iter().find(|s| !is_suite_name(s)) {
        return Err(format!(
            "the run's report names {bad:?}, which isn't a QML suite"
        ));
    }

    let paths = RunnerPaths::of(store.dir());
    let git = pinned_git(&paths, checkout, &[]);
    let in_worktree = worktree_env(&git_dir, worktree);
    let run = |args: &[&str]| {
        git.run_with(worktree, args, &in_worktree)
            .map(|out| out.trim().to_string())
            .map_err(|e| e.to_string())
    };
    let head_of = |full: &str| {
        run(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{full}^{{commit}}"),
        ])
        .ok()
        .filter(|c| !c.is_empty())
    };
    // The note's own commit is the one commit the run made on the note's build: only it lands.
    let base = note
        .build
        .commit
        .as_deref()
        .filter(|c| (7..=40).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(head_of)
        .ok_or_else(|| format!("note {id} names no build commit this repository holds"))?;
    let parent = head_of(&format!("{commit}^")).unwrap_or_default();
    if parent != base {
        return Err(format!(
            "note {id}'s commit {commit} isn't one commit on its build {base} (its parent is {}); \
             land takes only the note's own commit",
            if parent.is_empty() { "none" } else { &parent }
        ));
    }
    let full = format!("refs/heads/{branch}");
    // A branch that is only another name for one (a symbolic ref) is refused: it may be main.
    if let Ok(target) = run(&["symbolic-ref", "-q", &full]) {
        return Err(format!(
            "{branch} is another name for {target}; land moves only a branch of its own, never \
             main"
        ));
    }
    let before = match head_of(&full) {
        Some(before) => before,
        None if branch == DEFAULT_ONTO => {
            // Made from origin/main, tracking nothing; land never pushes it itself.
            let from = head_of("refs/remotes/origin/main").ok_or_else(|| {
                format!("there is no {DEFAULT_ONTO} branch, and no origin/main to make it from")
            })?;
            run(&["branch", "--no-track", DEFAULT_ONTO, &from])?;
            head_of(&full).ok_or_else(|| format!("{DEFAULT_ONTO} wasn't made"))?
        }
        None => {
            return Err(format!(
                "there is no local branch {branch} to land onto; land makes only {DEFAULT_ONTO}"
            ));
        }
    };

    // The runner's build folder is rebuilt from the rebased tree: it holds no note's build.
    store.clear_build().map_err(|e| e.to_string())?;
    // 1. The rebase of the proposed commit alone, by its id: the commits of its build stay.
    let mut utc = in_worktree.clone();
    utc.push(("TZ".into(), "UTC".into()));
    let rebased = git.run_with(
        worktree,
        &[
            "rebase",
            "--reset-author-date",
            "--onto",
            &full,
            &base,
            commit,
        ],
        &utc,
    );
    if let Err(e) = rebased {
        let aborted = git.run_with(worktree, &["rebase", "--abort"], &in_worktree);
        let _ = record_worktree_head(store, checkout, worktree);
        let left = match aborted {
            Ok(_) => "the rebase was dropped".to_string(),
            Err(abort) => format!("the rebase couldn't be dropped ({abort}), so it is still there"),
        };
        return Err(format!(
            "the rebase of note {id} onto {branch} failed: {e}\n{left}; {branch} is where it was \
             and the note stays approved: mark it escalated or rejected"
        ));
    }
    let landed = run(&["rev-parse", "--verify", "HEAD"])?;
    // The worktree's HEAD, which the rebase moved, is the runner's copy from here on.
    record_worktree_head(store, checkout, worktree)?;

    // 2. The suites the run named, on the rebased tree.
    if !suites.is_empty() {
        let failed = qml_checks(store, checkout, worktree, &suites, &mut |command, env| {
            run_check(checks, worktree, command, env)
        })
        .map_err(|e| e.to_string())?;
        if let Some(why) = failed {
            return Err(format!(
                "{why}\n{branch} is where it was and note {id} stays approved; the rebased \
                 commit {landed} is only in the runner worktree"
            ));
        }
    }

    // From here on, each git land runs comes right after the checks it made before its first:
    // nothing the suites or land's own git did may reach a git (a hook in the runner's hooks
    // folder, a changed git file).
    recheck_for_land(store, checkout, worktree, &git_dir)?;
    // 3. The fast-forward, to the commit by its id: no branch name is read after the check.
    git.fast_forward(worktree, &in_worktree, &landed, branch)
        .map_err(|e| {
            let e = e.to_string();
            // Git moves no branch that a checkout has checked out.
            let what = if e.contains("refusing to fetch into branch") {
                "; switch that checkout to another branch, then land again"
            } else {
                ""
            };
            format!("{e}\n{branch} is where it was{what}")
        })?;
    checks.after_fast_forward();
    recheck_for_land(store, checkout, worktree, &git_dir).map_err(|why| {
        format!(
            "{why}\n{branch} was fast-forwarded from {before} to {landed}; nothing was pushed. \
             To put it back: git -C \"{}\" update-ref refs/heads/{branch} {before} {landed}",
            checkout.to_string_lossy().replace('\\', "/")
        )
    })?;
    let now = head_of(&full);
    if now.as_deref() != Some(landed.as_str()) {
        return Err(format!(
            "{branch} points at {}, not at {landed}, after the fast-forward; nothing was pushed",
            now.as_deref().unwrap_or("nothing")
        ));
    }
    end_landing(store, id)?;
    let push = format!(
        "git -C \"{}\" {} push origin {landed}:refs/heads/{branch}",
        checkout.to_string_lossy().replace('\\', "/"),
        printed_pins()
    );
    Ok(Landed {
        branch: branch.to_string(),
        before,
        commit: landed,
        push,
    })
}

/// The suites the note's run named in `run/report.json`; none when it names none.
pub(crate) fn report_suites(store: &Store, id: &NoteId) -> Vec<String> {
    let report = store.note_dir(id).join("run").join("report.json");
    std::fs::read(&report)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|v| serde_json::from_value::<Vec<String>>(v["suites"].clone()).ok())
        .unwrap_or_default()
}
