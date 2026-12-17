//! The build stamp (QA-097; Appendix K's BuildStamp), Qt-free: the commit this build was made
//! from, whether its checkout had uncommitted changes, and its `plan-*` branch.
//!
//! `build.rs` records them at compile time, from `git rev-parse HEAD`, `git status --porcelain`
//! and the current branch, as `LIL_SOURCE_COMMIT` (40 or 64 hex digits), `LIL_SOURCE_DIRTY`
//! (`1` or `0`) and `LIL_PLAN_BRANCH` (set only when the branch matches `plan-*`), each empty
//! when nothing was recorded: in a `stable` build ([`BUILD_CHANNEL`]), or when git is missing or
//! fails. [`from_build_env`] reads those values; a build with no commit is unstamped, and so is
//! every `stable` build, whatever the values say.
//!
//! `build.rs` reruns when HEAD or the branch's ref moves, not when the index or the files change,
//! so `dirty` means "dirty when the build script last ran": a hint. The runner checks the
//! checkout's state itself.
//!
//! `build.rs` also records the checkout root as `LIL_SOURCE_ROOT`, for the runner only: it is not
//! part of [`BuildStamp`], so it never reaches `Core` or QML, nor a note.

use lil_platform::process_env::BUILD_CHANNEL;

/// What `Core` shows of the build: `sourceCommit`, `sourceDirty`, `planBranch` and, from
/// [`BuildStamp::stamped`], `sourceStamped`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BuildStamp {
    /// The commit the build was made from; `None` in an unstamped build.
    pub commit: Option<String>,
    /// Whether the checkout had uncommitted changes when the build script last ran (a hint, not
    /// rerun by edits alone); `false` when unstamped.
    pub dirty: bool,
    /// The branch it was built on, when that is a `plan-*` branch.
    pub plan_branch: Option<String>,
}

impl BuildStamp {
    /// Whether the build has a source stamp (a commit).
    pub fn stamped(&self) -> bool {
        self.commit.is_some()
    }
}

/// The stamp of a build on `channel` from the values `build.rs` recorded.
pub fn from_build_env(channel: &str, commit: &str, dirty: &str, plan_branch: &str) -> BuildStamp {
    let is_commit = matches!(commit.len(), 40 | 64)
        && commit
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if channel == "stable" || !is_commit {
        return BuildStamp::default();
    }
    let plan = plan_branch
        .strip_prefix("plan-")
        .is_some_and(|rest| !rest.is_empty());
    BuildStamp {
        commit: Some(commit.to_string()),
        dirty: dirty == "1",
        plan_branch: plan.then(|| plan_branch.to_string()),
    }
}

/// This build's stamp.
pub fn current() -> BuildStamp {
    from_build_env(
        BUILD_CHANNEL,
        env!("LIL_SOURCE_COMMIT"),
        env!("LIL_SOURCE_DIRTY"),
        env!("LIL_PLAN_BRANCH"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMIT: &str = "25b76c09a1f3e5d7b9c2e4f6a8b0c1d3e5f7a9b2";

    #[test] // spec: QA-097
    fn stamp_reads_commit_and_dirty_from_the_build_env() {
        let clean = from_build_env("dev", COMMIT, "0", "plan-4e");
        assert_eq!(
            clean,
            BuildStamp {
                commit: Some(COMMIT.to_string()),
                dirty: false,
                plan_branch: Some("plan-4e".to_string()),
            }
        );
        assert!(clean.stamped());

        let dirty = from_build_env("test-ab12", COMMIT, "1", "");
        assert_eq!(dirty.commit.as_deref(), Some(COMMIT));
        assert!(dirty.dirty);
        assert_eq!(dirty.plan_branch, None);
        assert!(dirty.stamped());

        // A SHA-256 repository's commit is 64 hex digits.
        let long = "ab".repeat(32);
        assert!(from_build_env("dev", &long, "0", "").stamped());

        // A branch that isn't `plan-*` is no plan branch, whatever reached the build.
        for branch in ["main", "p4e-task4", "plan-", "plans-4e", "xplan-4e"] {
            assert_eq!(
                from_build_env("dev", COMMIT, "0", branch).plan_branch,
                None,
                "{branch}"
            );
        }
    }

    #[test] // spec: QA-097
    fn stable_builds_are_unstamped() {
        // Even with values in the environment, a `stable` build has no stamp.
        let stable = from_build_env("stable", COMMIT, "1", "plan-4e");
        assert_eq!(stable, BuildStamp::default());
        assert!(!stable.stamped());
    }

    #[test] // spec: QA-097
    fn builds_without_git_are_unstamped() {
        // No git, or a `rev-parse` that failed: build.rs records nothing.
        let none = from_build_env("dev", "", "", "");
        assert_eq!(none, BuildStamp::default());
        assert!(!none.stamped());
        // Anything but a commit id is no commit.
        for commit in [
            "HEAD",
            "25b76c09",
            "zz".repeat(20).as_str(),
            &COMMIT.to_uppercase(),
        ] {
            assert!(
                !from_build_env("dev", commit, "0", "").stamped(),
                "{commit}"
            );
        }
    }

    #[test] // spec: QA-097
    fn the_stamp_has_no_source_root() {
        // The checkout root (`LIL_SOURCE_ROOT`) is the runner's only: this destructuring lists
        // every field, so a new one, a root among them, fails to compile here.
        let BuildStamp {
            commit,
            dirty,
            plan_branch,
        } = current();
        let _ = (commit, dirty, plan_branch);
    }
}
