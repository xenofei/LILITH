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
//! removed (`GIT_REPO_VARS`), for at most the caller's limit ([`GIT_RUN_LIMIT`]). A timeout kills
//! `git` itself, not processes it started ([`run_git_whole`]: them too), and is logged. Each run
//! logs its [`timing`] lines.
//!
//! The doctor's config values come from one run ([`Store::repo_config`]): starting a program is
//! the slow part, and slower still where something looks at each one that starts.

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

use super::write::{Store, blocking};

/// The Git floor (OPS-006), a security floor: 2.56.1 or later.
pub const GIT_FLOOR: (u64, u64, u64) = (2, 56, 1);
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

/// The keys [`Store::repo_config`] reads, as `git config --get-regexp` matches them (sections
/// and names in lower case). The two `include` rows show which file is the repository's own
/// ([`RepoConfig::of`]), and `core.repositoryformatversion`, which `git init` always writes,
/// that git read one at all ([`repo_config`]). Nothing else in the config, such as a header with
/// a token, leaves git.
const REPO_KEYS: &str = r"^(include\.path|includeif\..*\.path|core\.(autocrlf|hookspath|ignorecase|longpaths|repositoryformatversion)|lfs\.setlockablereadonly)$";
/// That read, as a [`timing`] line names it.
const REPO_KEYS_NAME: &str = "the doctor's keys";

/// `git <args>` as a [`timing`] line names it: the subcommand and, of `config`, the key (or
/// [`REPO_KEYS_NAME`]), each only as one of the fixed words above. So no argument, whatever a
/// caller passes, gets into a line.
fn timing_name(args: &[&str]) -> String {
    let mut words = args.iter().filter(|a| !a.starts_with('-'));
    let mut next = |listed: &[&'static str]| {
        let word = words.next();
        let known = listed.iter().find(|l| Some(*l) == word);
        known.copied().unwrap_or("other")
    };
    match next(TIMED_COMMANDS) {
        "config" if args.last() == Some(&REPO_KEYS) => format!("config {REPO_KEYS_NAME}"),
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
    /// It ran past its limit and was stopped: nothing is known to be wrong.
    TimedOut,
}

impl GitRunError {
    /// What went wrong with `` `shown` `` (the command as typed).
    pub(crate) fn why(&self, shown: &str) -> String {
        match self {
            GitRunError::Missing => format!("`{shown}` could not run: git is not on PATH"),
            GitRunError::Start(e) => format!("`{shown}` could not run: {e}"),
            GitRunError::TimedOut => {
                format!(
                    "`{shown}` didn't answer in time and was stopped; nothing is known to be wrong"
                )
            }
        }
    }
}

/// Runs `git <args>` in `cwd` (module docs) and returns what it printed and its exit code (a
/// non-zero code is the caller's to read).
///
/// # Errors
/// [`GitRunError`] when `git` isn't on `PATH`, can't be started, or runs past `limit`.
async fn run_git(
    cwd: &Path,
    args: &[&str],
    git_env: &[(OsString, OsString)],
    limit: Duration,
) -> Result<Captured, GitRunError> {
    run_with(
        cwd,
        args,
        git_env,
        move |git, args, cwd, env| run_hidden_without(git, args, cwd, env, GIT_REPO_VARS, limit),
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
    limit: Duration,
) -> Result<Captured, GitRunError> {
    run_with(
        cwd,
        args,
        git_env,
        move |git, args, cwd, env| {
            let mut stdout = String::new();
            let mut line = |line: &str| {
                stdout.push_str(line);
                stdout.push('\n');
                ControlFlow::Continue(())
            };
            let ended =
                run_hidden_streaming(git, args, cwd, env, GIT_REPO_VARS, b"", limit, &mut line)?;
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
async fn run_git_with_input(
    cwd: &Path,
    args: &[&str],
    input: Vec<u8>,
    git_env: &[(OsString, OsString)],
    limit: Duration,
) -> Result<CapturedBytes, GitRunError> {
    run_with(
        cwd,
        args,
        git_env,
        move |git, args, cwd, env| {
            run_hidden_with_input(git, args, cwd, env, GIT_REPO_VARS, &input, limit)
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

/// Why a read of the repository gave nothing.
#[derive(Debug)]
pub(crate) enum GitFailure {
    /// Git gave no answer.
    Run(GitRunError),
    /// Git answered that it can't: what it said.
    Said(String),
}

impl From<GitRunError> for GitFailure {
    fn from(e: GitRunError) -> GitFailure {
        GitFailure::Run(e)
    }
}

/// What the workspace repository's git config says of the keys the doctor looks at, each as the
/// `git config --get` of that key alone gives it: the last value wins, and a key without a value
/// is an empty text or, as a boolean, true.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct RepoConfig {
    /// `core.longpaths` in the repository's own config file (`--local --type=bool`, which
    /// doesn't follow `[include]`); `None` when unset or no boolean.
    pub(crate) own_longpaths: Option<bool>,
    /// `lfs.setlockablereadonly`, likewise.
    pub(crate) own_lockable: Option<bool>,
    /// The effective `core.autocrlf`, as it is written.
    pub(crate) autocrlf: Option<String>,
    /// The effective `core.hooksPath`.
    pub(crate) hooks_path: Option<String>,
    /// The effective `core.ignorecase`; false when unset or no boolean.
    pub(crate) ignorecase: bool,
}

/// What git says, in effect, of a folder it takes for no repository although it holds `.git`: it
/// then reads only the person's own config, and exits as if none of the keys were set.
const NO_REPOSITORY: &str = "git doesn't accept this folder as a repository, for example because \
     another account owns it or its .git folder is damaged (`git status` there says why)";

impl RepoConfig {
    /// Reads what `git config -z --show-scope --show-origin --get-regexp` printed: per value,
    /// its scope, its file, and `<key>\n<value>` (`<key>` alone without a value), each ended by
    /// a NUL, in the order git applies them. The first `local` one is in the repository's own
    /// file: a value from an included file follows the own file's `include` row. `None` without
    /// a `local` one: git read no repository.
    fn of(printed: &str) -> Option<RepoConfig> {
        let mut read = RepoConfig::default();
        let mut own_file = None;
        let mut fields = printed.split_terminator('\0');
        while let (Some(scope), Some(file), Some(entry)) =
            (fields.next(), fields.next(), fields.next())
        {
            let own = scope == "local" && *own_file.get_or_insert(file) == file;
            let (key, value) = match entry.split_once('\n') {
                Some((key, value)) => (key, Some(value)),
                None => (entry, None),
            };
            let text = || Some(value.unwrap_or_default().trim().to_string());
            match key {
                "core.longpaths" if own => read.own_longpaths = git_bool(value),
                "lfs.setlockablereadonly" if own => read.own_lockable = git_bool(value),
                "core.autocrlf" => read.autocrlf = text(),
                "core.hookspath" => read.hooks_path = text(),
                "core.ignorecase" => read.ignorecase = git_bool(value) == Some(true),
                _ => {}
            }
        }
        own_file.map(|_| read)
    }
}

/// `value` as git reads a boolean (`git_parse_maybe_bool`): a key without a value is true, an
/// empty one false; `true`, `yes`, `on`, `false`, `no` and `off` in any case; else a C integer
/// (decimal, `0x` or octal, with `k`, `m` or `g`), true unless 0. `None` for anything else.
fn git_bool(value: Option<&str>) -> Option<bool> {
    let Some(value) = value else {
        return Some(true);
    };
    match value.to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" => return Some(true),
        "" | "false" | "no" | "off" => return Some(false),
        _ => {}
    }
    let number = value.trim_start();
    let number = number.strip_prefix(['+', '-']).unwrap_or(number);
    let hex = number.strip_prefix("0x").or(number.strip_prefix("0X"));
    let (digits, radix) = match hex {
        Some(digits) => (digits, 16),
        None if number.starts_with('0') => (number, 8),
        None => (number, 10),
    };
    let end = digits
        .find(|c: char| !c.is_digit(radix))
        .unwrap_or(digits.len());
    let factor = match digits[end..].to_ascii_lowercase().as_str() {
        "" => 1,
        "k" => 1 << 10,
        "m" => 1 << 20,
        "g" => 1 << 30,
        _ => return None,
    };
    let n = i64::from_str_radix(&digits[..end], radix).ok()?;
    let limit = i64::from(i32::MAX) + i64::from(value.trim_start().starts_with('-'));
    (n.checked_mul(factor)? <= limit).then_some(n != 0)
}

impl Store {
    /// Runs `git <args>` in the workspace root with `git_env` added to its environment, and
    /// returns what it printed and its exit code (a non-zero code is the caller's to read).
    ///
    /// # Errors
    /// [`GitRunError`] when `git` isn't on `PATH`, can't be started, or runs past `limit`.
    pub(crate) async fn git(
        &self,
        args: &[&str],
        git_env: &[(OsString, OsString)],
        limit: Duration,
    ) -> Result<Captured, GitRunError> {
        run_git(self.root(), args, git_env, limit).await
    }

    /// [`Store::git`] with `input` on `git`'s stdin and the output kept as bytes
    /// (`git cat-file --batch-check` and `--batch`, the doctor's `git.plain_binaries`).
    ///
    /// # Errors
    /// As [`Store::git`].
    pub(crate) async fn git_with_input(
        &self,
        args: &[&str],
        input: Vec<u8>,
        git_env: &[(OsString, OsString)],
        limit: Duration,
    ) -> Result<CapturedBytes, GitRunError> {
        run_git_with_input(self.root(), args, input, git_env, limit).await
    }

    /// The config values the doctor looks at ([`repo_config`]).
    ///
    /// # Errors
    /// As [`repo_config`].
    pub(crate) async fn repo_config(
        &self,
        git_env: &[(OsString, OsString)],
        limit: Duration,
    ) -> Result<RepoConfig, GitFailure> {
        repo_config(self.root(), git_env, limit).await
    }
}

/// The config values the doctor looks at, of the repository at `root`, read with one `git` run
/// that takes no optional lock (QA-108).
///
/// # Errors
/// [`GitFailure`] when git gives no answer, can't read the config or takes the folder for no
/// repository ([`NO_REPOSITORY`]).
async fn repo_config(
    root: &Path,
    git_env: &[(OsString, OsString)],
    limit: Duration,
) -> Result<RepoConfig, GitFailure> {
    let args = [
        "--no-optional-locks",
        "config",
        "-z",
        "--show-scope",
        "--show-origin",
        "--get-regexp",
        REPO_KEYS,
    ];
    let out = run_git(root, &args, git_env, limit).await?;
    match out.code {
        // 1: none of the keys is set.
        Some(0 | 1) => {
            RepoConfig::of(&out.stdout).ok_or_else(|| GitFailure::Said(NO_REPOSITORY.to_string()))
        }
        _ => Err(GitFailure::Said(out.stderr.trim().to_string())),
    }
}

#[cfg(test)]
mod tests {
    use lil_testkit::TestEnv;
    use lil_testkit::files::write_file;

    use super::*;

    /// One read gives what a `git config --get` of each key gave, whatever shape the config has.
    #[tokio::test] // spec: QA-108, CORE-040
    async fn one_read_gives_what_a_get_of_each_key_gives() {
        let env = TestEnv::new();
        let ws = env.make_workspace("config");
        env.git_init(&ws);
        let git_env = env.git_env();
        let config = ws.join(".git").join("config");
        let global = env.git_profile().join(".gitconfig");
        write_file(
            &ws.join(".git").join("more"),
            b"[core]\n longpaths = true\n hooksPath = C:/Fake/more\n autocrlf = input\n\
              [lfs]\n setlockablereadonly = false\n",
        );
        let mut cases: Vec<(String, String)> = [
            // Nothing set; only the person's own config; both, where the repository's wins.
            ("", ""),
            ("", "[core]\n longpaths = true\n autocrlf = true\n hooksPath = C:/Fake/hooks\n ignorecase = yes\n"),
            ("[core]\n autocrlf = false\n hooksPath = ' x '\n ignorecase = no\n longpaths = no\n", "[core]\n autocrlf = Input\n ignorecase\n"),
            // Twice: the last wins. No value. An empty one. Letter case.
            ("[core]\n longpaths = false\n longpaths = true\n autocrlf = true\n autocrlf = false\n", ""),
            ("[core]\n longpaths\n autocrlf\n ignorecase\n[lfs]\n setlockablereadonly\n", ""),
            // (Without a value it stops git from reading the repository's own keys: on its own.)
            ("[core]\n autocrlf\n hooksPath\n", ""),
            ("[core]\n longpaths =\n autocrlf =\n hooksPath =\n ignorecase =\n[lfs]\n setlockablereadonly =\n", ""),
            ("[CORE]\n LongPaths = TRUE\n[LFS]\n SetLockableReadonly = Off\n", ""),
            // Included files, before, between and after the repository's own values.
            ("[include]\n path = more\n", ""),
            ("[include]\n path = more\n[core]\n longpaths = false\n autocrlf = false\n", ""),
            ("[core]\n longpaths = false\n hooksPath = C:/Fake/own\n[include]\n path = more\n", ""),
            ("[includeIf \"gitdir/i:**\"]\n path = more\n[lfs]\n setlockablereadonly = true\n", ""),
            ("[include]\n path = missing\n[core]\n longpaths = true\n", ""),
        ]
        .map(|(own, person)| (own.to_string(), person.to_string()))
        .into();
        for value in [
            "yes",
            "ON",
            "1",
            "0",
            "-1",
            "+0",
            "00",
            "010",
            "08",
            "0x0",
            "0x1F",
            "0x",
            "1k",
            "2G",
            "0g",
            "2147483647",
            "2147483648",
            "-2147483648",
            "1 ",
            "\" 1\"",
            "\"1 \"",
            "1kb",
            "t",
            "maybe",
        ] {
            let key = |name| format!(" {name} = {value}\n");
            let own = format!(
                "[core]\n{}{}[lfs]\n{}",
                key("longpaths"),
                key("ignorecase"),
                key("setlockablereadonly")
            );
            cases.push((own, String::new()));
        }
        for (own, person) in cases {
            write_file(
                &config,
                format!("[core]\n repositoryformatversion = 0\n{own}").as_bytes(),
            );
            write_file(&global, person.as_bytes());
            let get = async |how: &[&str], key: &str| {
                let args = [&["config"], how, &["--get", key]].concat();
                let out = run_git(&ws, &args, &git_env, GIT_RUN_LIMIT).await.unwrap();
                (out.code == Some(0)).then(|| out.stdout.trim().to_string())
            };
            let flag = |v: Option<String>| v.map(|v| v == "true");
            let own_bool = ["--local", "--type=bool"];
            let want = RepoConfig {
                own_longpaths: flag(get(&own_bool, "core.longpaths").await),
                own_lockable: flag(get(&own_bool, "lfs.setlockablereadonly").await),
                autocrlf: get(&[], "core.autocrlf").await,
                hooks_path: get(&[], "core.hooksPath").await,
                ignorecase: flag(get(&["--bool"], "core.ignorecase").await) == Some(true),
            };
            let read = repo_config(&ws, &git_env, GIT_RUN_LIMIT).await.unwrap();
            assert_eq!(read, want, "own:\n{own}\nperson's:\n{person}");
        }
    }

    /// A config git can't read is git's to say, not an unset key.
    #[tokio::test] // spec: QA-108
    async fn a_config_git_cannot_read_is_no_answer() {
        let env = TestEnv::new();
        let ws = env.make_workspace("broken");
        env.git_init(&ws);
        write_file(&ws.join(".git").join("config"), b"[core\n");
        let read = repo_config(&ws, &env.git_env(), GIT_RUN_LIMIT).await;
        assert!(
            matches!(&read, Err(GitFailure::Said(said)) if said.contains("bad config")),
            "{read:?}"
        );
    }

    /// A folder git takes for no repository, because another account owns it or its `.git` is
    /// damaged, gives no answer: its keys aren't unset, also with the person's own config read.
    #[tokio::test] // spec: QA-108
    async fn a_repository_git_does_not_accept_is_no_answer() {
        let env = TestEnv::new();
        let git_env = env.git_env();
        let another_owner: Vec<(OsString, OsString)> = git_env
            .iter()
            .cloned()
            .chain([("GIT_TEST_ASSUME_DIFFERENT_OWNER".into(), "1".into())])
            .collect();
        write_file(
            &env.git_profile().join(".gitconfig"),
            b"[core]\n autocrlf = true\n",
        );
        let owned = env.make_workspace("owned");
        env.git_init(&owned);
        let damaged = env.make_workspace("damaged");
        write_file(&damaged.join(".git").join("description"), b"no HEAD here\n");
        assert!(repo_config(&owned, &git_env, GIT_RUN_LIMIT).await.is_ok());
        for (ws, git_env) in [(&owned, &another_owner), (&damaged, &git_env)] {
            let read = repo_config(ws, git_env, GIT_RUN_LIMIT).await;
            assert!(
                matches!(&read, Err(GitFailure::Said(said)) if said == NO_REPOSITORY),
                "{read:?}"
            );
        }
    }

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
            (
                &["config", "-z", "--get-regexp", REPO_KEYS],
                "config the doctor's keys",
            ),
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
