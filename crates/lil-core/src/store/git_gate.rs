//! The git gate (ARCH-083; Appendix E write step 2): store writes wait while git works on the
//! workspace, for up to [`GIT_WAIT`], then fail with `store.git_busy`.
//!
//! Git counts as busy while the watcher's flag is set ([`GitGate::set_busy`]: `index.lock`
//! appeared or `HEAD` moved, until git has been quiet and the post-git rescan has run) **or**
//! while `<ws>\.git\index.lock` exists. The gate checks that file itself with one
//! `GetFileAttributesW`, so a write never races git during the watcher's batch window, or when
//! no watcher runs at all (CORE-010: the store owns the gate, the watcher only sets its flag).
//!
//! **The git folder** is resolved once, when the gate is made (the workspace's open): `.git`
//! is usually a folder, but in a linked worktree, a submodule or a repository made with
//! `--separate-git-dir` it is a file holding `gitdir: <path>` (absolute, or relative to the
//! workspace folder). The gate then checks `<that folder>\index.lock`, and the watcher watches
//! that folder's `index.lock` and `HEAD` ([`GitGate::git_dir`]).
//!
//! **A stale lock** (ARCH-083; Appendix M "Detectors", "Fixes"): the gate also tells the
//! diagnostics when `index.lock` was last written ([`GitGate::lock_written`]) and whether a
//! process holds it open ([`GitGate::lock_held`]), each read when it is asked, and removes it,
//! and only it, for the fix "Remove the stale lock" ([`GitGate::remove_lock_if`]). The core
//! never removes the lock by itself.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use lil_platform::timing;

use super::fsops;
use super::write::StoreError;

/// How long a store write waits for git ("queues its writes for up to 60 s", ARCH-083).
pub const GIT_WAIT: Duration = Duration::from_secs(60);
/// How often a waiting write looks again (tokio time).
pub const GIT_POLL: Duration = Duration::from_millis(250);
/// The age past which an `index.lock` that no process holds, while no git runs, is stale
/// (ARCH-083; Appendix M "Values").
pub const STALE_LOCK_AGE: Duration = Duration::from_secs(60);

/// Whether git is working on the workspace.
#[derive(Debug)]
pub struct GitGate {
    busy: AtomicBool,
    /// The repository's git folder ([`git_dir_of`]).
    dir: PathBuf,
    /// `<git folder>\index.lock`.
    lock: PathBuf,
    /// The lock as a finding names it ([`GitGate::lock_name`]).
    lock_name: String,
    /// Why a `.git` file couldn't be followed, if it couldn't ([`GitGate::problem`]).
    problem: Option<String>,
}

/// How a finding names a lock outside the workspace folder (a linked worktree's, a submodule's,
/// `--separate-git-dir`'s): with no part of its path, so the finding's message, data and key
/// hold no folder name (a project's title, a user's name). The fix's confirmation shows the
/// whole path, and the confirmation's record holds it; no diagnostics bundle includes either.
pub const OUTSIDE_LOCK_NAME: &str = "index.lock in a git folder outside the workspace";

/// The longest `.git` file read: a `gitdir:` line is one path.
const GITDIR_FILE_MAX: u64 = 64 * 1024;

/// The git folder of the workspace folder `root`: `<root>\.git`, unless that is a file whose
/// first `gitdir: <path>` line names another folder (a linked worktree, a submodule,
/// `--separate-git-dir`); a relative path is relative to `root`, and `.` and `..` are
/// resolved. A `.git` file that can't be read, or holds no such line, leaves `<root>\.git`
/// ([`GitGate::problem`] says why; the store reports it).
pub fn git_dir_of(root: &Path) -> PathBuf {
    git_dir_and_problem(root).0
}

/// [`git_dir_of`], with why a `.git` file couldn't be followed, if it couldn't.
fn git_dir_and_problem(root: &Path) -> (PathBuf, Option<String>) {
    let dot = root.join(".git");
    let is_file = std::fs::symlink_metadata(lil_platform::fs::long_path(&dot))
        .is_ok_and(|m| m.is_file() && m.len() <= GITDIR_FILE_MAX);
    if !is_file {
        return (dot, None);
    }
    let text = match std::fs::read_to_string(lil_platform::fs::long_path(&dot)) {
        Ok(text) => text,
        Err(e) => return (dot, Some(format!("the .git file can't be read: {e}"))),
    };
    let Some(target) = text
        .lines()
        .find_map(|l| l.trim_start_matches('\u{feff}').strip_prefix("gitdir:"))
        .map(str::trim)
        .filter(|t| !t.is_empty())
    else {
        return (dot, Some("the .git file holds no gitdir line".to_string()));
    };
    let named = PathBuf::from(target.replace('/', "\\"));
    let joined = if named.is_absolute() {
        named
    } else {
        root.join(named)
    };
    let mut resolved = PathBuf::new();
    for part in joined.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                resolved.pop();
            }
            other => resolved.push(other),
        }
    }
    (resolved, None)
}

impl GitGate {
    /// The gate of the workspace folder `root`, not busy, at the git folder [`git_dir_of`]
    /// resolves.
    pub fn new(root: &Path) -> GitGate {
        let (dir, problem) = git_dir_and_problem(root);
        let lock = dir.join("index.lock");
        let lock_name = match lock.strip_prefix(root) {
            Ok(inside) => inside.display().to_string(),
            Err(_) => OUTSIDE_LOCK_NAME.to_string(),
        };
        GitGate {
            busy: AtomicBool::new(false),
            lock,
            lock_name,
            dir,
            problem,
        }
    }

    /// Why the workspace's `.git` file couldn't be followed (it can't be read, or names no
    /// git folder), so the gate checks `<root>\.git`; `None` when it could, or there is none.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// The repository's git folder, whose `index.lock` the gate checks.
    pub fn git_dir(&self) -> &Path {
        &self.dir
    }

    /// The watcher's flag: set when git starts, cleared after the post-git rescan.
    pub fn set_busy(&self, busy: bool) {
        self.busy.store(busy, Ordering::SeqCst);
    }

    /// The watcher's flag is set, or `<git folder>\index.lock` exists (`fs::attributes`; any
    /// answer but "not found" counts as there, so an unreadable lock still holds writes back).
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst) || self.lock_exists()
    }

    /// Whether `<git folder>\index.lock` exists.
    pub fn lock_exists(&self) -> bool {
        match lil_platform::fs::attributes(&self.lock) {
            Ok(_) => true,
            Err(e) => !matches!(e.raw_os_error(), Some(2 | 3)),
        }
    }

    /// `<git folder>\index.lock`.
    pub fn lock_path(&self) -> &Path {
        &self.lock
    }

    /// The lock as a finding names it: `.git\index.lock` when the git folder is in the
    /// workspace folder, else [`OUTSIDE_LOCK_NAME`]; never a path outside the workspace.
    pub fn lock_name(&self) -> &str {
        &self.lock_name
    }

    /// When `index.lock` was last written; `None` when there is none. A link is read itself,
    /// never followed, as [`GitGate::remove_lock_if`] opens it. Read only.
    ///
    /// # Errors
    /// Its metadata can't be read.
    pub fn lock_written(&self) -> io::Result<Option<SystemTime>> {
        match std::fs::symlink_metadata(lil_platform::fs::long_path(&self.lock)) {
            Ok(meta) => Ok(Some(meta.modified()?)),
            Err(e) if matches!(e.raw_os_error(), Some(2 | 3)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Whether a process holds `index.lock` open; `None` when there is none. It is opened
    /// with no sharing and closed at once, never changed: an open handle anywhere makes that
    /// open fail with error 32 (`fsops::remove_if`, which here decides to remove nothing).
    ///
    /// # Errors
    /// It can't be opened for another reason (access denied).
    pub fn lock_held(&self) -> io::Result<Option<bool>> {
        match fsops::remove_if(&self.lock, &|_| Ok(false)) {
            Ok(_) => Ok(Some(false)),
            Err(e) if e.raw_os_error() == Some(32) => Ok(Some(true)),
            Err(e) if matches!(e.raw_os_error(), Some(2 | 3)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Removes `index.lock`, and nothing else, when `still` says so: it is opened with no
    /// sharing, `still` decides through that handle, and the file is deleted through the same
    /// handle, so no process can open it between the decision and the delete (a process that
    /// holds it already makes the open fail with error 32). Returns whether it was removed.
    /// The fix "Remove the stale lock" alone calls it (ARCH-083).
    ///
    /// # Errors
    /// It can't be opened (gone: error 2; held: error 32) or deleted, or `still` failed.
    pub fn remove_lock_if(&self, still: &dyn Fn(&File) -> io::Result<bool>) -> io::Result<bool> {
        fsops::remove_if(&self.lock, still)
    }

    /// Returns once git isn't busy, looking every [`GIT_POLL`] (tokio time); with or without a
    /// watcher.
    ///
    /// # Errors
    /// [`StoreError::GitBusy`] when git is still busy after `budget`.
    pub async fn wait_clear(&self, budget: Duration) -> Result<(), StoreError> {
        if !self.is_busy() {
            return Ok(());
        }
        let deadline = tokio::time::Instant::now() + budget;
        tracing::info!("git is working on the workspace; the write waits");
        let clear = async {
            loop {
                let now = tokio::time::Instant::now();
                if now >= deadline {
                    return Err(StoreError::GitBusy);
                }
                tokio::time::sleep(GIT_POLL.min(deadline - now)).await;
                if !self.is_busy() {
                    return Ok(());
                }
            }
        };
        timing::waited("git gate", clear).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use lil_testkit::TestEnv;
    use lil_testkit::files::write_file;

    use super::*;

    #[tokio::test(start_paused = true)] // spec: ARCH-083
    async fn git_gate_waits_up_to_60_s_then_git_busy() {
        let env = TestEnv::new();
        let gate = Arc::new(GitGate::new(env.root()));
        assert!(!gate.is_busy());
        gate.wait_clear(GIT_WAIT)
            .await
            .expect("a free gate passes at once");

        gate.set_busy(true);
        let waiting = {
            let gate = gate.clone();
            tokio::spawn(async move { gate.wait_clear(GIT_WAIT).await })
        };
        tokio::time::sleep(Duration::from_secs(59)).await;
        assert!(!waiting.is_finished(), "still waiting after 59 s");
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(waiting.await.unwrap(), Err(StoreError::GitBusy));

        // Cleared within the budget: the wait ends then.
        let start = tokio::time::Instant::now();
        let waiting = {
            let gate = gate.clone();
            tokio::spawn(async move { gate.wait_clear(GIT_WAIT).await })
        };
        tokio::time::sleep(Duration::from_secs(5)).await;
        gate.set_busy(false);
        assert_eq!(waiting.await.unwrap(), Ok(()));
        assert!(start.elapsed() < Duration::from_secs(6));
    }

    /// A lock outside the workspace folder is named with no part of its path: a git folder on
    /// a home share, or under a project's folder. Its path is still the whole one.
    #[test] // spec: ARCH-083
    fn a_lock_outside_the_workspace_is_named_without_its_path() {
        let env = TestEnv::new();
        let root = env.make_workspace("outside");
        for git_dir in [r"\\srv\home$\someone\repo.git", r"D:\Projects\Secret.git"] {
            write_file(
                &root.join(".git"),
                format!("gitdir: {git_dir}\n").as_bytes(),
            );
            let gate = GitGate::new(&root);
            assert_eq!(gate.lock_name(), OUTSIDE_LOCK_NAME);
            assert_eq!(gate.lock_path(), Path::new(git_dir).join("index.lock"));
        }
    }

    #[test] // spec: ARCH-083
    fn a_gitdir_file_points_the_gate_at_the_real_git_folder() {
        // Minor 1 of the plan-2b review: a linked worktree, a submodule or
        // `--separate-git-dir` has a `.git` file, and git's `index.lock` is in the folder it
        // names.
        let env = TestEnv::new();
        let root = env.make_workspace("worktree");
        let real = env
            .root()
            .join("repo")
            .join(".git")
            .join("worktrees")
            .join("ws");
        write_file(&real.join("HEAD"), b"ref: refs/heads/main\n");
        write_file(
            &root.join(".git"),
            format!("gitdir: {}\n", real.display()).as_bytes(),
        );
        let gate = GitGate::new(&root);
        assert_eq!(gate.git_dir(), real);
        assert!(!gate.is_busy());
        write_file(&real.join("index.lock"), b"");
        assert!(gate.is_busy(), "the real index.lock holds writes back");
        // A finding names a lock outside the workspace folder with no part of its path.
        assert_eq!(gate.lock_name(), OUTSIDE_LOCK_NAME);
        // `<root>\.git\index.lock` can't exist (`.git` is a file), and the gate never looks
        // there.
        assert!(!root.join(".git").is_dir());

        // A relative gitdir (a submodule's `../.git/modules/<name>`), with `/` separators.
        let sub = env.root().join("super").join("lib");
        let modules = env
            .root()
            .join("super")
            .join(".git")
            .join("modules")
            .join("lib");
        write_file(&modules.join("HEAD"), b"ref: refs/heads/main\n");
        write_file(&sub.join(".git"), b"gitdir: ../.git/modules/lib\r\n");
        assert_eq!(git_dir_of(&sub), modules);

        // A plain `.git` folder, or none, is used as it is; so is a `.git` file without a
        // gitdir line.
        let plain = env.make_workspace("plain");
        assert_eq!(git_dir_of(&plain), plain.join(".git"));
        write_file(&plain.join(".git"), b"not a gitdir file\n");
        assert_eq!(git_dir_of(&plain), plain.join(".git"));
    }
}
