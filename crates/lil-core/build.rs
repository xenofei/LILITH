//! Claims from commits (QA-114; PDF-R12; Appendix M "Claims from commits"): the finding ids of
//! the `Fixes: F-<id>` lines of the commits reachable from HEAD, from the commit that adds this
//! script on (merge commits skipped, as the bug-fix check skips them), each with the committer
//! time of the newest commit that names it and the number of those commits, recorded as
//! `LIL_FIX_CLAIMS`: `F-<id>@<unix seconds>@<commits>`, sorted, comma-separated, in every
//! channel (a finding id is not personal). The number is the fix's place in the id's line of
//! fixes: a rebase or cherry-pick keeps it, and a new fix commit for the id raises it. At start
//! the core claims each open finding the list names that hasn't happened again under a build
//! with that fix.
//!
//! - **The reading** is `lil-protocol`'s `src/commit_trailers.rs`, which `lil dev fix-check`
//!   uses too: a line anywhere in the message, its key at the line's start in any letter case.
//! - **No git** (a source tarball, or a repository git can't read): the list is empty, and
//!   claims come only from fix buttons and "Mark as fixed". In a shallow clone the boundary
//!   commit shows this script as added, so the trailers are read from that commit on.
//! - **When it runs again:** when HEAD moves. `rerun-if-changed` names the worktree's `HEAD` and
//!   its reflog `logs/HEAD` (written on every commit, checkout or reset in this worktree, even
//!   when the branch's ref lives only in `packed-refs`), the loose ref HEAD names and
//!   `packed-refs`, each only when it exists: Cargo treats a missing watched path as changed
//!   at every build, which would rebuild the core every time. Also this script and the reader
//!   it includes. Every git command carries `--no-optional-locks` and `GIT_OPTIONAL_LOCKS=0`,
//!   so a build never takes a git lock and leaves the index as it was.
//! - **The build's own commit** (the environment record's `suite.commit`, QA-110): HEAD's commit
//!   id as `LIL_SUITE_COMMIT` and its committer time in Unix seconds as `LIL_SUITE_COMMITTED`,
//!   both empty with no git. The environment record carries the list's ids with their numbers
//!   (`suite.fixes`, `F-<id>@<commits>`): an occurrence counts against a claim when the build
//!   it happened under held at least as many fix commits for the id as the claiming build
//!   (Appendix M "Claims from commits").

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "../lil-protocol/src/commit_trailers.rs"]
mod trailers;

/// This script, as its repository names it.
const SCRIPT: &str = "crates/lil-core/build.rs";

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=../lil-protocol/src/commit_trailers.rs");
    let claims = claims().unwrap_or_default();
    let list: Vec<String> = claims
        .iter()
        .map(|(id, (secs, n))| format!("{id}@{secs}@{n}"))
        .collect();
    println!("cargo::rustc-env=LIL_FIX_CLAIMS={}", list.join(","));
    let (commit, committed) = head().unwrap_or_default();
    println!("cargo::rustc-env=LIL_SUITE_COMMIT={commit}");
    println!("cargo::rustc-env=LIL_SUITE_COMMITTED={committed}");
}

/// HEAD's commit id and its committer time (Unix seconds); `None` with no git.
fn head() -> Option<(String, String)> {
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR")?)
        .join("..")
        .join("..");
    let out = git(&root, &["log", "-1", "--format=%H %ct", "HEAD"])?;
    let (commit, secs) = out.trim().split_once(' ')?;
    let valid = commit.len() >= 40 && commit.bytes().all(|b| b.is_ascii_hexdigit());
    (valid && secs.parse::<i64>().is_ok()).then(|| (commit.to_string(), secs.to_string()))
}

/// `git <args>` in `root`, without optional locks: its output when it succeeded.
fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The claims (module docs): each finding id with the newest committer time (Unix seconds) of
/// a commit naming it and the number of commits naming it; `None` with no git.
fn claims() -> Option<BTreeMap<String, (i64, u32)>> {
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR")?)
        .join("..")
        .join("..");
    let git_dir = PathBuf::from(git(&root, &["rev-parse", "--absolute-git-dir"])?.trim());
    let common = PathBuf::from(
        git(
            &root,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )?
        .trim(),
    );
    let mut watched = vec![
        git_dir.join("HEAD"),
        git_dir.join("logs").join("HEAD"),
        common.join("packed-refs"),
    ];
    if let Some(head_ref) = git(&root, &["symbolic-ref", "-q", "HEAD"]) {
        watched.push(common.join(head_ref.trim()));
    }
    for path in watched.iter().filter(|p| p.is_file()) {
        println!("cargo::rerun-if-changed={}", path.display());
    }
    // The commit that adds this script: the oldest one reachable from HEAD.
    let added = git(
        &root,
        &[
            "log",
            "--diff-filter=A",
            "--format=%H",
            "HEAD",
            "--",
            SCRIPT,
        ],
    )?;
    let added = added.lines().last()?.trim().to_string();
    // Each commit as `<committer time>\x01<message>\x00`.
    let commits = git(
        &root,
        &[
            "log",
            "--no-merges",
            "--format=%ct%x01%B%x00",
            "HEAD",
            "--not",
            &format!("{added}^@"),
        ],
    )?;
    let mut claims = BTreeMap::new();
    for commit in commits.split('\0') {
        let Some((secs, message)) = commit.trim_start().split_once('\u{1}') else {
            continue;
        };
        let Ok(secs) = secs.trim().parse::<i64>() else {
            continue;
        };
        let mut ids = trailers::fixes_in_message(message);
        ids.sort();
        ids.dedup();
        for id in ids {
            let (newest, n) = claims.entry(id).or_insert((secs, 0));
            *newest = (*newest).max(secs);
            *n += 1;
        }
    }
    Some(claims)
}
