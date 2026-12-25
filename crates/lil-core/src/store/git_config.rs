//! The core's only `git` runner (CORE-040, ARCH-085): `workspace.doctor` reads and writes the
//! workspace repository's own config through [`Store::git`], so a repository-config write is
//! the store's, like every other workspace write (ARCH-002, the intent of ARCH-112). The one use
//! that needs no workspace, the diagnostics check `git_floor` (OPS-006), reads the Git and
//! git-lfs versions through [`run_git`] in a folder of its own.
//!
//! Each run is `run_hidden` (no console window, stdin empty or the caller's input, output
//! captured) of the `git` on `PATH`, in the workspace root (or the caller's folder), with the
//! caller's git environment added (`CoreConfig.git_env`: empty in production, the test profile
//! in in-process tests, QA-038) and the variables that would point `git` at another repository
//! removed (`GIT_REPO_VARS`), for at most 30 s. A timeout kills `git` itself, not processes it
//! started ([`run_git_whole`]: them too), and is logged. Each run logs its [`timing`] lines.

use std::cell::Cell;
use std::ffi::{OsStr, OsString};
use std::future::Future;
use std::io;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use lil_platform::process::{
    Captured, CapturedBytes, GIT_REPO_VARS, find_on_path, run_hidden_streaming,
    run_hidden_with_input, run_hidden_without,
};
use lil_platform::timing;

use super::write::{Store, StoreError, blocking};

/// How long one `git` run may take before it is killed.
pub const GIT_RUN_LIMIT: Duration = Duration::from_secs(30);

tokio::task_local! {
    /// How many `git` runs the pass of this task has made ([`timed_pass`]).
    static RUNS: Cell<u32>;
}

/// Runs `pass` (a doctor pass, or the named check `id` alone) and logs its [`timing`] lines: how
/// many `git` runs it made, and how long it took.
pub(crate) async fn timed_pass<F: Future>(id: &str, pass: F) -> F::Output {
    let counted = RUNS.scope(Cell::new(0), async {
        let done = pass.await;
        let git_runs = RUNS.with(Cell::get);
        tracing::debug!(target: timing::TARGET, id, git_runs, "pass");
        done
    });
    timing::timed("pass", id, counted).await
}

/// The subcommands and config keys a [`timing`] line names; any other word is `other`.
const TIMED_COMMANDS: &[&str] = &["cat-file", "config", "lfs", "ls-files", "version"];
const TIMED_KEYS: &[&str] = &[
    "core.autocrlf",
    "core.hooksPath",
    "core.ignorecase",
    "core.longpaths",
    "lfs.setlockablereadonly",
];

/// `git <args>` as a [`timing`] line names it: the subcommand and, of `config`, the key, each
/// only as one of the fixed words above. So no argument, whatever a caller passes, gets into a
/// line.
fn timing_name(args: &[&str]) -> String {
    let mut words = args.iter().filter(|a| !a.starts_with('-'));
    let mut next = |listed: &[&'static str]| {
        let word = words.next();
        let known = listed.iter().find(|l| Some(*l) == word);
        known.copied().unwrap_or("other")
    };
    match next(TIMED_COMMANDS) {
        "config" => format!("config {}", next(TIMED_KEYS)),
        command => command.to_string(),
    }
}

/// Why a `git` run gave no exit code.
#[derive(Debug)]
pub(crate) enum GitRunError {
    /// No `git` on `PATH`.
    Missing,
    /// It couldn't be started.
    Start(io::Error),
    /// It ran past [`GIT_RUN_LIMIT`] and was stopped.
    TimedOut,
}

impl GitRunError {
    /// What went wrong with `` `shown` `` (the command as typed).
    pub(crate) fn why(&self, shown: &str) -> String {
        match self {
            GitRunError::Missing => format!("`{shown}` could not run: git is not on PATH"),
            GitRunError::Start(e) => format!("`{shown}` could not run: {e}"),
            GitRunError::TimedOut => format!(
                "`{shown}` did not finish within {} s and was stopped",
                GIT_RUN_LIMIT.as_secs()
            ),
        }
    }
}

/// Runs `git <args>` in `cwd` (module docs) and returns what it printed and its exit code (a
/// non-zero code is the caller's to read).
///
/// # Errors
/// [`GitRunError`] when `git` isn't on `PATH`, can't be started, or runs past 30 s.
pub(crate) async fn run_git(
    cwd: &Path,
    args: &[&str],
    git_env: &[(OsString, OsString)],
) -> Result<Captured, GitRunError> {
    run_with(
        cwd,
        args,
        git_env,
        |git, args, cwd, env| run_hidden_without(git, args, cwd, env, GIT_REPO_VARS, GIT_RUN_LIMIT),
        |c: &Captured| c.code,
    )
    .await
}

/// [`run_git`] in a kill-on-close job object: what `git` starts (`git-lfs`) ends with it, at its
/// limit, and with the core at the latest.
///
/// # Errors
/// As [`run_git`].
pub(crate) async fn run_git_whole(
    cwd: &Path,
    args: &[&str],
    git_env: &[(OsString, OsString)],
) -> Result<Captured, GitRunError> {
    run_with(
        cwd,
        args,
        git_env,
        |git, args, cwd, env| {
            let mut stdout = String::new();
            let mut line = |line: &str| {
                stdout.push_str(line);
                stdout.push('\n');
                ControlFlow::Continue(())
            };
            let ended = run_hidden_streaming(
                git,
                args,
                cwd,
                env,
                GIT_REPO_VARS,
                b"",
                GIT_RUN_LIMIT,
                &mut line,
            )?;
            Ok(Captured {
                code: ended.code,
                stdout,
                stderr: ended.stderr,
            })
        },
        |c: &Captured| c.code,
    )
    .await
}

/// [`run_git`] with `input` on `git`'s stdin and the output kept as bytes.
///
/// # Errors
/// As [`run_git`].
pub(crate) async fn run_git_with_input(
    cwd: &Path,
    args: &[&str],
    input: Vec<u8>,
    git_env: &[(OsString, OsString)],
) -> Result<CapturedBytes, GitRunError> {
    run_with(
        cwd,
        args,
        git_env,
        move |git, args, cwd, env| {
            run_hidden_with_input(git, args, cwd, env, GIT_REPO_VARS, &input, GIT_RUN_LIMIT)
        },
        |c: &CapturedBytes| c.code,
    )
    .await
}

/// Finds `git` and calls `run` with it off the async threads; a run with no exit `code` ran past
/// its limit, which is logged.
async fn run_with<T, F>(
    cwd: &Path,
    args: &[&str],
    git_env: &[(OsString, OsString)],
    run: F,
    code: fn(&T) -> Option<i32>,
) -> Result<T, GitRunError>
where
    T: Send + 'static,
    F: FnOnce(&Path, &[&OsStr], &Path, &[(OsString, OsString)]) -> io::Result<T> + Send + 'static,
{
    let cwd: PathBuf = cwd.to_path_buf();
    let owned: Vec<OsString> = args.iter().map(OsString::from).collect();
    let env = git_env.to_vec();
    let _ = RUNS.try_with(|n| n.set(n.get() + 1));
    let name = timing_name(args);
    let command = name.clone();
    let asked = Instant::now();
    let run = blocking(move || {
        let worker_ms = timing::ms(asked.elapsed());
        let _run =
            tracing::debug_span!(target: timing::TARGET, "git", command, worker_ms).entered();
        let Some(git) = find_on_path("git") else {
            return Ok(Err(GitRunError::Missing));
        };
        let args: Vec<&OsStr> = owned.iter().map(OsString::as_os_str).collect();
        Ok(run(&git, &args, &cwd, &env).map_err(GitRunError::Start))
    });
    let ran = timing::timed("git", &name, run).await;
    let captured = ran.map_err(GitRunError::Start)??;
    if code(&captured).is_none() {
        let shown = shown(args);
        tracing::warn!(answered = true, command = %shown, "git ran past its time limit and was stopped");
        return Err(GitRunError::TimedOut);
    }
    Ok(captured)
}

/// `git <args>`, as typed.
fn shown(args: &[&str]) -> String {
    format!("git {}", args.join(" "))
}

/// A failed run as the store's error.
fn store_error(args: &[&str], e: &GitRunError) -> StoreError {
    StoreError::Io {
        path: ".git".to_string(),
        why: e.why(&shown(args)),
    }
}

impl Store {
    /// Runs `git <args>` in the workspace root with `git_env` added to its environment, and
    /// returns what it printed and its exit code (a non-zero code is the caller's to read:
    /// `git config --get` exits 1 for an unset key).
    ///
    /// # Errors
    /// `store.io` when `git` isn't on `PATH`, can't be started, or runs past 30 s.
    pub async fn git(
        &self,
        args: &[&str],
        git_env: &[(OsString, OsString)],
    ) -> Result<Captured, StoreError> {
        run_git(self.root(), args, git_env)
            .await
            .map_err(|e| store_error(args, &e))
    }

    /// [`Store::git`] with `input` on `git`'s stdin and the output kept as bytes
    /// (`git cat-file --batch-check` and `--batch`, the doctor's `git.plain_binaries`).
    ///
    /// # Errors
    /// As [`Store::git`].
    pub async fn git_with_input(
        &self,
        args: &[&str],
        input: Vec<u8>,
        git_env: &[(OsString, OsString)],
    ) -> Result<CapturedBytes, StoreError> {
        run_git_with_input(self.root(), args, input, git_env)
            .await
            .map_err(|e| store_error(args, &e))
    }
}

#[cfg(test)]
mod tests {
    use super::timing_name;

    /// Only the listed words get into a timing line, wherever a caller puts a path or a value.
    #[test] // spec: QA-031
    fn a_timing_name_never_holds_an_argument() {
        let path = r"C:\Users\Fake\Sample Name";
        for (args, name) in [
            (
                &["--no-optional-locks", "ls-files", "-z", "--", path][..],
                "ls-files",
            ),
            (
                &["config", "--local", "core.longpaths", "true"],
                "config core.longpaths",
            ),
            (&["config", "--get", "user.name"], "config other"),
            (&["config", "-f", path, "core.longpaths"], "config other"),
            (&["-C", path, "ls-files"], "other"),
            (&["-c", "user.name=Sample Name", "ls-files"], "other"),
            (
                &[
                    "-c",
                    "k=v",
                    "-C",
                    path,
                    "config",
                    "user.name",
                    "Sample Name",
                ],
                "other",
            ),
            (&[path], "other"),
            (&[], "other"),
        ] {
            assert_eq!(timing_name(args), name, "{args:?}");
        }
    }
}
