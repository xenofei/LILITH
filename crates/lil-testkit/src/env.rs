//! `TestEnv`: an `Env` whose every root lives under a fresh temporary directory (QA-038,
//! QA-040).
//!
//! Creating a `TestEnv` arms the process-global harness guard in `lil-platform`. From then on,
//! any `Env` method in the process that would return the owner's real `<App>` location, under
//! the new or the legacy app name (roaming or local `<App>*` folders, a per-volume local-data
//! folder, the real registry root or credential prefix), panics with
//! `test resolved a real LILITH location: ...`, and resolving a stable or dev `Env` from the
//! real system panics too (one built from explicit roots is checked at use).
//!
//! A `TestEnv` also runs the real `lil` with the child environment of its test channel
//! ([`TestEnv::lil`]), lays out workspaces and state databases, and on drop drains any core
//! still serving its channel (QA-041), so no core outlives its test and no temporary folder
//! stays locked. It then removes its folder with [`crate::cleanup`], which clears sealed
//! read-only files, never follows a junction out of the folder, retries briefly while another
//! handle still holds a file, and reports anything it had to leave. The same goes for its
//! channel's Qt cache folder, `LILITH-test-<id>` in the real local app-data folder, which an
//! app run on the channel creates there. Its channel's registry root,
//! `HKCU\Software\LILITH-test-<id>`, names its owner process from the start and is removed on
//! drop, before its folders. A later process's first `TestEnv` sweeps what killed tests left
//! ([`sweep`]): in the temporary folder and in the real local folder, every folder named
//! `lil-testenv-*` or `LILITH-test-<id>`, and the registry root of each id they name, looked up
//! by its exact name (a root without an owner, an older test kit's, goes with the folder that
//! names it too). A few at a time, under a cross-process lock: the next processes go on at once
//! until all ids had their turn, and then none sweeps for 10 minutes ([`sweep_when_due`]). It
//! also renames a long leftovers log to `<log>.old` and cuts that copy to its tail
//! ([`trim_log`]).
//!
//! A registry root with no folder left is never found that way, and stays. Finding it takes a
//! listing of `HKCU\Software`, which can take seconds while other tests write their keys there and
//! holds up every process start meanwhile. So nothing here removes a folder while its root is
//! still there: a root that can't be removed keeps its folders, in the drop and in the sweep. Two
//! things can still part them: a cleaner from outside, such as Windows emptying the temporary
//! folder, and a program that outlives its test and writes the root again after the removal (a
//! `lil doctor` or an app that registers its handlers). The root left is one small key that
//! nothing reads; `lil-test-keys`, run by hand while no test runs, lists those and removes them
//! ([`orphaned_keys`]).

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::hash::{BuildHasher, RandomState};
use std::io::{BufRead as _, Read, Write as _};
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once, OnceLock, PoisonError, mpsc};
use std::time::{Duration, Instant, SystemTime};

use lil_platform::desktop::TestRegistryRoot;
use lil_platform::{
    Channel, ENV_CHANNEL, ENV_TEST_DOCTOR_STDIN, ENV_TEST_GIT_VERSIONS, ENV_TEST_PARENT_PID,
    ENV_TEST_ROOT, Env, RealLocations, Roots, TEST_PIPE_SID, arm_test_guard, names,
};

use crate::bins::ensure_built;

/// The Git and Git LFS versions every child of a test env gives the diagnostics check
/// `git_floor` (`LIL_TEST_GIT_VERSIONS`): both at or above the floor (OPS-006), so no test
/// depends on the machine's Git. A test that needs others replaces the variable.
pub const PASSING_GIT_VERSIONS: &str = "2.47.1.windows.1|3.8.0";
use crate::core::DrainCounts;
use crate::gitops::LEAKY_GIT_VARS;

/// A core's restic on a test channel (`lil_core::config::ENV_TEST_RESTIC_EXE`).
const ENV_TEST_RESTIC_EXE: &str = "LIL_TEST_RESTIC_EXE";
/// The SHA-256 a test core checks its restic against (`lil_core::config::ENV_TEST_RESTIC_PIN`).
const ENV_TEST_RESTIC_PIN: &str = "LIL_TEST_RESTIC_PIN";

/// The stand-in restic's SHA-256, lowercase hex, read once.
fn stand_in_restic_sha256() -> String {
    static SHA: OnceLock<String> = OnceLock::new();
    SHA.get_or_init(|| crate::files::sha256_file(&ensure_built().test_restic))
        .clone()
}

/// An isolated `Env`: channel `Test(<8 lowercase hex>)`, roots under a fresh temporary
/// directory that is deleted on drop.
pub struct TestEnv {
    pub env: Env,
    /// What the drop's cleanup did (probes, retries and hellos), shared with the test that
    /// checks it.
    drain_counts: Arc<DrainCounts>,
    /// Set once this env started a `lil` that may outlive the call ([`TestEnv::lil_spawn`]) or a
    /// core ([`crate::CoreFixture`]): the drop then gives a pipe that is not there yet a short
    /// retry, since such a process may still be starting.
    pub(crate) launched: AtomicBool,
    /// The temporary directory. Removed by this type's drop (or [`TestEnv::close`]), not by
    /// `tempfile`, whose removal stops at the first locked file and discards the error.
    root: PathBuf,
    /// Set by [`TestEnv::close`]: the drop then has nothing left to do.
    closed: bool,
}

/// What a finished `lil` run printed and returned.
#[derive(Debug, Clone)]
pub struct LilOutput {
    /// The exit code; -1 if `lil` ended without one.
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
    /// Wall time from start to exit. For reports only, never for assertions (QA-031).
    pub elapsed: Duration,
}

impl TestEnv {
    /// Arms the guard with the real locations, then builds the isolated `Env`. Its folder is
    /// `%TEMP%\lil-testenv-<id>-<random>`, `<id>` being its channel's. The first one in a
    /// process sweeps what killed tests left, when that is due ([`sweep_when_due`]).
    ///
    /// # Panics
    /// If the known folders cannot be resolved or the temporary directory cannot be created.
    pub fn new() -> TestEnv {
        TestEnv::make("lil-testenv-".to_string())
    }

    /// [`TestEnv::new`], with `label` in the temporary directory's name
    /// (`lil-testenv-<label>-<id>-<random>`). Spaces and non-ASCII letters are kept, so paths
    /// with them get exercised.
    pub fn with_label(label: &str) -> TestEnv {
        TestEnv::make(format!("lil-testenv-{label}-"))
    }

    fn make(prefix: String) -> TestEnv {
        static SWEPT: Once = Once::new();
        arm_test_guard(real_locations().clone());
        SWEPT.call_once(|| {
            sweep_when_due(
                SWEEP_LOCK,
                &std::env::temp_dir(),
                SystemTime::now,
                &sweep_leftovers,
            );
        });

        // The id in the folder's name is how the sweep finds the channel's registry key.
        let id = unique_id();
        let root = tempfile::Builder::new()
            .prefix(&format!("{prefix}{id}-"))
            .tempdir()
            .expect("cannot create the test directory")
            .keep();
        let roots = Roots {
            roaming: root.join("roaming"),
            local: root.join("local"),
            user_profile: root.join("profile"),
        };
        for r in [&roots.roaming, &roots.local, &roots.user_profile] {
            std::fs::create_dir_all(r).expect("cannot create a test root");
        }
        let env = Env::with_roots(Channel::Test(id), roots, TEST_PIPE_SID.to_string());
        // The channel's registry root names its owner, so no sweep removes it while this
        // process lives; the drop removes it.
        let marked = process_owner()
            .ok_or_else(|| std::io::Error::other("this process's start time can't be read"))
            .and_then(|owner| lil_platform::desktop::mark_test_registry_owner(&env, &owner));
        if let Err(e) = marked {
            eprintln!("the test registry root's owner can't be written: {e}");
        }
        TestEnv {
            env,
            drain_counts: Arc::default(),
            launched: AtomicBool::new(false),
            root,
            closed: false,
        }
    }

    /// The temporary directory that holds every root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The variables that put a child process on this test channel: `LIL_CHANNEL=test-<id>`,
    /// `LIL_TEST_ROOT=<root>` and `LIL_TEST_PARENT_PID=<this process>`, the test answers of
    /// `lil doctor` and the Git versions of `git_floor` ([`PASSING_GIT_VERSIONS`]), then
    /// [`TestEnv::git_env`], so every `lil` and core a test starts, and every `git` they run,
    /// is isolated from the system and user git config (QA-038). Before the git isolation, a
    /// core's restic is the stand-in (`LIL_TEST_RESTIC_EXE`), pinned to its own SHA-256
    /// (`LIL_TEST_RESTIC_PIN`), so no test core runs a real restic (OPS-090) and `lil doctor`'s
    /// tool check passes where no restic was fetched; a test that wants otherwise sets them
    /// again after these. The same type as `SpawnRequest::extra_env`.
    pub fn child_env(&self) -> Vec<(OsString, OsString)> {
        let mut vars = vec![
            (
                OsString::from(ENV_CHANNEL),
                OsString::from(self.env.channel().to_string()),
            ),
            (
                OsString::from(ENV_TEST_ROOT),
                self.root().as_os_str().to_owned(),
            ),
            (
                OsString::from(ENV_TEST_PARENT_PID),
                OsString::from(std::process::id().to_string()),
            ),
            // Tests answer `lil doctor` through a pipe (a person's `lil doctor` takes answers
            // only from a terminal).
            (OsString::from(ENV_TEST_DOCTOR_STDIN), OsString::from("1")),
            // The diagnostics check `git_floor` reads these instead of the machine's Git.
            (
                OsString::from(ENV_TEST_GIT_VERSIONS),
                OsString::from(PASSING_GIT_VERSIONS),
            ),
            (
                OsString::from(ENV_TEST_RESTIC_EXE),
                ensure_built().test_restic.as_os_str().to_owned(),
            ),
            (
                OsString::from(ENV_TEST_RESTIC_PIN),
                OsString::from(stand_in_restic_sha256()),
            ),
        ];
        vars.extend(self.git_env());
        vars
    }

    /// Runs the test build of `lil` with `args`, in [`TestEnv::root`], with
    /// [`TestEnv::child_env`] and an empty stdin, and waits for it. `lil` itself runs through
    /// `std::process::Command` because its output must be captured; any core it starts goes
    /// through `lil-platform`'s detached spawn and inherits none of these pipes.
    ///
    /// # Panics
    /// If `lil` cannot be started; if it runs longer than 120 s (it is killed); or if its
    /// stdout or stderr stays open after it exited (a process it started inherited them). The
    /// message carries what `lil` printed so far.
    pub fn lil(&self, args: &[&str]) -> LilOutput {
        self.run_lil(self.root(), args, None)
    }

    /// [`TestEnv::lil`] run in the folder `dir` instead of [`TestEnv::root`] (the `cli`
    /// workspace chain looks at the current folder, ARCH-030).
    pub fn lil_in(&self, dir: &Path, args: &[&str]) -> LilOutput {
        self.run_lil(dir, args, None)
    }

    /// [`TestEnv::lil`] with `stdin` written to `lil`'s standard input, which is then closed.
    pub fn lil_with_stdin(&self, args: &[&str], stdin: &str) -> LilOutput {
        self.run_lil(self.root(), args, Some(stdin))
    }

    /// [`TestEnv::lil`] run in `dir`, with the variables in `extra` added after
    /// [`TestEnv::child_env`] (each replaces one of the same name) and `stdin`, if any, written
    /// to `lil`'s standard input: for `lil hook` and `lil doctor` runs that need the fake
    /// `claude` on `PATH` or `LIL_ENGINE`.
    pub fn lil_in_with(
        &self,
        dir: &Path,
        args: &[&str],
        extra: &[(&str, OsString)],
        stdin: Option<&str>,
    ) -> LilOutput {
        self.run_lil_with(dir, args, extra, stdin)
    }

    /// Starts `lil` like [`TestEnv::lil`] but does not wait: for long-running commands such as
    /// `lil events --follow`. Stdin is empty; stdout is read line by line through
    /// [`LilChild::stdout_lines`], and stderr is drained on a thread of its own
    /// ([`LilChild::stderr_so_far`]). Dropping the [`LilChild`] kills `lil` if it still runs.
    ///
    /// # Panics
    /// If `lil` cannot be started.
    pub fn lil_spawn(&self, args: &[&str]) -> LilChild {
        self.lil_spawn_with(args, &[])
    }

    /// [`TestEnv::lil_spawn`] with the variables in `extra` added after
    /// [`TestEnv::child_env`] (each replaces one of the same name).
    pub fn lil_spawn_with(&self, args: &[&str], extra: &[(&str, OsString)]) -> LilChild {
        self.launched.store(true, Ordering::Relaxed);
        let mut cmd = self.lil_command(self.root(), args);
        cmd.envs(extra.iter().map(|(k, v)| (*k, v)));
        LilChild::spawn(&mut cmd, format!("lil {}", args.join(" ")), false)
    }

    /// [`TestEnv::lil_spawn`] with stdin open, for answers a test types while `lil` runs
    /// ([`LilChild::answer`]).
    pub fn lil_spawn_answering(&self, args: &[&str]) -> LilChild {
        self.launched.store(true, Ordering::Relaxed);
        let mut cmd = self.lil_command(self.root(), args);
        LilChild::spawn(&mut cmd, format!("lil {}", args.join(" ")), true)
    }

    fn lil_command(&self, dir: &Path, args: &[&str]) -> Command {
        let mut cmd = Command::new(&ensure_built().lil);
        cmd.args(args).current_dir(dir);
        self.apply_child_env(&mut cmd);
        cmd
    }

    /// Gives `cmd` this channel's environment: removes [`LEAKY_GIT_VARS`] (inherited or set
    /// on `cmd`), then adds [`TestEnv::child_env`].
    pub(crate) fn apply_child_env(&self, cmd: &mut Command) {
        for var in LEAKY_GIT_VARS {
            cmd.env_remove(var);
        }
        cmd.envs(self.child_env());
    }

    fn run_lil(&self, dir: &Path, args: &[&str], stdin: Option<&str>) -> LilOutput {
        self.run_lil_with(dir, args, &[], stdin)
    }

    fn run_lil_with(
        &self,
        dir: &Path,
        args: &[&str],
        extra: &[(&str, OsString)],
        stdin: Option<&str>,
    ) -> LilOutput {
        let lil = &ensure_built().lil;
        let start = Instant::now();
        let deadline = start + LIL_DEADLINE;
        let mut command = self.lil_command(dir, args);
        for (name, value) in extra {
            command.env(name, value);
        }
        let mut child = command
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("cannot start {}: {e}", lil.display()));
        // Written from another thread, so a `lil` that prints before it reads cannot deadlock.
        let writer = match (stdin, child.stdin.take()) {
            (Some(text), Some(mut pipe)) => {
                let text = text.to_string();
                Some(std::thread::spawn(move || {
                    let _ = pipe.write_all(text.as_bytes());
                }))
            }
            _ => None,
        };
        let stdout = Captured::read(child.stdout.take());
        let stderr = Captured::read(child.stderr.take());
        let report = |what: &str, stdout: &Captured, stderr: &Captured| -> String {
            format!(
                "`lil {}` {what}\nstdout so far: {}\nstderr so far: {}",
                args.join(" "),
                stdout.text(),
                stderr.text()
            )
        };

        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {}
                Err(e) => panic!("waiting for {} failed: {e}", lil.display()),
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                stdout.wait_closed(PIPE_GRACE);
                stderr.wait_closed(PIPE_GRACE);
                panic!(
                    "{}",
                    report(
                        &format!("did not exit within {LIL_DEADLINE:?}; it was killed"),
                        &stdout,
                        &stderr
                    )
                );
            }
            std::thread::sleep(POLL);
        };
        // `lil` has exited, so its pipes close unless a process it started inherited them
        // (spec Appendix D: a core never holds the caller's output).
        if !(stdout.wait_closed(PIPE_GRACE) && stderr.wait_closed(PIPE_GRACE)) {
            panic!(
                "{}",
                report(
                    &format!(
                        "exited ({status}), but its stdout or stderr stayed open: a process it started inherited them"
                    ),
                    &stdout,
                    &stderr
                )
            );
        }
        if let Some(writer) = writer {
            let _ = writer.join();
        }
        LilOutput {
            code: status.code().unwrap_or(-1),
            stdout: stdout.text(),
            stderr: stderr.text(),
            elapsed: start.elapsed(),
        }
    }

    /// Creates `<root>\ws-<name>\lilith.yaml` containing `name: <name>` and returns the
    /// workspace folder.
    pub fn make_workspace(&self, name: &str) -> PathBuf {
        self.make_workspace_with(name, names::WORKSPACE_FILE)
    }

    /// A workspace from before the rename (R4): `<root>\ws-<name>\` with only the legacy
    /// workspace file (`names::LEGACY_WORKSPACE_FILE`) containing `name: <name>`.
    pub fn make_legacy_workspace(&self, name: &str) -> PathBuf {
        self.make_workspace_with(name, names::LEGACY_WORKSPACE_FILE)
    }

    fn make_workspace_with(&self, name: &str, file: &str) -> PathBuf {
        let ws = self.root().join(format!("ws-{name}"));
        std::fs::create_dir_all(&ws)
            .unwrap_or_else(|e| panic!("cannot create {}: {e}", ws.display()));
        let manifest = ws.join(file);
        std::fs::write(&manifest, format!("name: {name}\n"))
            .unwrap_or_else(|e| panic!("cannot write {}: {e}", manifest.display()));
        ws
    }

    /// Registers `ws` in this channel's `data_dir\suite.toml`: adds a `[[workspaces]]` entry
    /// unless one has this path, and makes it `default_workspace` when `default` is true.
    /// Other keys in the file are kept. The path is written as given.
    ///
    /// # Panics
    /// If the file cannot be read or written, or `ws` is not valid UTF-8.
    pub fn register_workspace(&self, ws: &Path, default: bool) {
        let file = self.env.suite_toml();
        let path = ws
            .to_str()
            .unwrap_or_else(|| panic!("{} is not valid UTF-8", ws.display()))
            .to_string();
        let mut table: toml::Table = match std::fs::read_to_string(&file) {
            Ok(text) => text
                .parse()
                .unwrap_or_else(|e| panic!("{} is not TOML: {e}", file.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => toml::Table::new(),
            Err(e) => panic!("cannot read {}: {e}", file.display()),
        };
        let entries = table
            .entry("workspaces")
            .or_insert_with(|| toml::Value::Array(Vec::new()))
            .as_array_mut()
            .unwrap_or_else(|| panic!("`workspaces` in {} is not an array", file.display()));
        let listed = entries
            .iter()
            .any(|e| e.get("path").and_then(toml::Value::as_str) == Some(path.as_str()));
        if !listed {
            let mut entry = toml::Table::new();
            entry.insert("path".into(), toml::Value::String(path.clone()));
            entries.push(toml::Value::Table(entry));
        }
        if default {
            table.insert("default_workspace".into(), toml::Value::String(path));
        }
        let text = toml::to_string(&table).expect("a TOML table serialises");
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)
                .unwrap_or_else(|e| panic!("cannot create {}: {e}", parent.display()));
        }
        std::fs::write(&file, text)
            .unwrap_or_else(|e| panic!("cannot write {}: {e}", file.display()));
    }

    /// Merges `toml_fragment` into this channel's `suite.toml` (created when missing): tables
    /// merge key by key, at any depth, and every other value in the fragment replaces the one
    /// in the file. Comments in the file are not kept.
    ///
    /// # Panics
    /// If the fragment or the file is not TOML, or the file cannot be written.
    pub fn suite_toml_set(&self, toml_fragment: &str) {
        fn merge(into: &mut toml::Table, from: toml::Table) {
            for (key, value) in from {
                match (into.get_mut(&key), value) {
                    (Some(toml::Value::Table(old)), toml::Value::Table(new)) => merge(old, new),
                    (_, value) => {
                        into.insert(key, value);
                    }
                }
            }
        }
        let fragment: toml::Table = toml_fragment
            .parse()
            .unwrap_or_else(|e| panic!("the suite.toml fragment is not TOML: {e}"));
        let file = self.env.suite_toml();
        let mut table: toml::Table = match std::fs::read_to_string(&file) {
            Ok(text) => text
                .parse()
                .unwrap_or_else(|e| panic!("{} is not TOML: {e}", file.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => toml::Table::new(),
            Err(e) => panic!("cannot read {}: {e}", file.display()),
        };
        merge(&mut table, fragment);
        let text = toml::to_string(&table).expect("a TOML table serialises");
        crate::files::write_file(&file, text.as_bytes());
    }

    /// This process's `PATH` with the test binaries' folder first, for a child that must find
    /// the fake `claude.exe` (or another test binary) by name. The real `PATH` is never changed.
    ///
    /// # Panics
    /// If a `PATH` entry holds a `;`.
    pub fn path_with_testbins(&self) -> OsString {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let dirs = std::iter::once(ensure_built().dir.clone()).chain(std::env::split_paths(&path));
        std::env::join_paths(dirs).expect("PATH entries without ';'")
    }

    /// Creates or opens the SQLite database at `path` (creating its parent folders, ruling
    /// P13) and sets its `user_version` and its journal mode: `wal` when `wal` is true, else
    /// `delete`. No tables are created. Used to fake a newer or an older state
    /// database.
    ///
    /// # Panics
    /// If the folder or the database cannot be written.
    pub fn write_state_db_version(&self, path: &Path, user_version: i64, wal: bool) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .unwrap_or_else(|e| panic!("cannot create {}: {e}", parent.display()));
        }
        let db = rusqlite::Connection::open(path)
            .unwrap_or_else(|e| panic!("cannot open {}: {e}", path.display()));
        let wanted = if wal { "wal" } else { "delete" };
        let mode: String = db
            .query_row(&format!("PRAGMA journal_mode = {wanted}"), [], |r| r.get(0))
            .unwrap_or_else(|e| panic!("cannot set the journal mode of {}: {e}", path.display()));
        assert_eq!(mode.to_ascii_lowercase(), wanted, "{}", path.display());
        db.pragma_update(None, "user_version", user_version)
            .unwrap_or_else(|e| panic!("cannot set user_version of {}: {e}", path.display()));
        db.close()
            .unwrap_or_else(|(_, e)| panic!("cannot close {}: {e}", path.display()));
    }

    /// Takes SQLite's exclusive lock on the database `path` (made if missing) and holds it until
    /// the returned value drops, as a writer mid-transaction does: another connection's read
    /// then fails with "database is locked".
    ///
    /// # Panics
    /// If the database can't be opened or locked.
    pub fn lock_db(&self, path: &Path) -> DbLock {
        let conn = rusqlite::Connection::open(path)
            .unwrap_or_else(|e| panic!("cannot open {}: {e}", path.display()));
        conn.execute_batch("BEGIN EXCLUSIVE")
            .unwrap_or_else(|e| panic!("cannot lock {}: {e}", path.display()));
        DbLock { _conn: conn }
    }

    /// Lays out the SQLite database `path` as a crash mid-write leaves it: `path` with a hot
    /// rollback journal `<path>-journal` beside it. The database (journal mode `delete`,
    /// `user_version` set) holds table `t` with [`HOT_JOURNAL_ROWS`] rows whose `x` starts with
    /// `before`; a transaction then rewrote every row to start with `after`, with a cache small
    /// enough that SQLite wrote changed pages into the file before the commit, and the files
    /// were copied at that moment. A read-write open rolls the journal back, after which every
    /// `x` starts with `before` again.
    ///
    /// # Panics
    /// If a step fails or the journal comes out empty.
    pub fn write_hot_journal_db(&self, path: &Path, user_version: i64) {
        let dir = path.parent().expect("the database has a folder");
        std::fs::create_dir_all(dir)
            .unwrap_or_else(|e| panic!("cannot create {}: {e}", dir.display()));
        let live = dir.join("hot-journal-source.db");
        let live_journal = dir.join("hot-journal-source.db-journal");
        let db = rusqlite::Connection::open(&live)
            .unwrap_or_else(|e| panic!("cannot open {}: {e}", live.display()));
        let padding = "x".repeat(1000);
        db.execute_batch(
            "PRAGMA journal_mode = DELETE; PRAGMA cache_size = 8;
             CREATE TABLE t (n INTEGER PRIMARY KEY, x TEXT NOT NULL);",
        )
        .expect("set up the source database");
        db.execute_batch("BEGIN").unwrap();
        for n in 0..HOT_JOURNAL_ROWS {
            db.execute(
                "INSERT INTO t (n, x) VALUES (?1, ?2)",
                rusqlite::params![n, format!("before {padding}")],
            )
            .unwrap();
        }
        db.execute_batch("COMMIT").unwrap();
        db.pragma_update(None, "user_version", user_version)
            .unwrap();
        db.execute_batch("BEGIN; UPDATE t SET x = 'after' || substr(x, 7);")
            .expect("the open transaction");
        let journal = std::fs::read(&live_journal)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", live_journal.display()));
        assert!(!journal.is_empty(), "the open transaction wrote no journal");
        let bytes =
            std::fs::read(&live).unwrap_or_else(|e| panic!("cannot read {}: {e}", live.display()));
        std::fs::write(path, bytes)
            .unwrap_or_else(|e| panic!("cannot write {}: {e}", path.display()));
        let mut journal_path = path.as_os_str().to_owned();
        journal_path.push("-journal");
        std::fs::write(&journal_path, journal)
            .unwrap_or_else(|e| panic!("cannot write the journal of {}: {e}", path.display()));
        db.execute_batch("ROLLBACK").unwrap();
        drop(db);
        for leftover in [&live, &live_journal] {
            let _ = std::fs::remove_file(leftover);
        }
    }
}

/// The rows of [`TestEnv::write_hot_journal_db`]'s table `t`.
pub const HOT_JOURNAL_ROWS: i64 = 300;

impl Default for TestEnv {
    fn default() -> Self {
        TestEnv::new()
    }
}

impl TestEnv {
    /// What the drop does, now, for a fixture that has closed everything that held files in
    /// the folder (its hub and state databases) and wants to know the folder went: drains any
    /// core still on the channel, removes the folder (retrying for up to 2 s while another
    /// handle holds a file), and does the same for the channel's Qt cache folder in the real
    /// local app-data folder (`LILITH-test-<id>`); it returns what it had to leave, each entry as
    /// `<path>: <error>`. Leftovers are also reported as the drop reports them. When the
    /// channel's registry root can't be removed, both folders stay, for the sweep to find it by.
    ///
    /// # Errors
    /// The entries left behind.
    pub fn close(mut self) -> Result<(), Vec<String>> {
        self.closed = true;
        self.clean_up(
            &lil_platform::desktop::remove_test_registry,
            &crate::cleanup::report_leftovers,
        )
    }

    /// The timing lines ([`lil_platform::timing`]) a failed test prints: what an in-process core
    /// kept, and those in the logs of the channel's processes.
    fn timing_lines(&self) -> String {
        let mut lines = lil_platform::timing::take_kept();
        for file in std::fs::read_dir(self.env.logs_dir())
            .into_iter()
            .flatten()
            .flatten()
        {
            let log = std::fs::read(file.path()).unwrap_or_default();
            let log = String::from_utf8_lossy(&log);
            let timed = log
                .lines()
                .filter(|l| l.contains(lil_platform::timing::TARGET));
            timed.for_each(|line| {
                lines.push_str(line);
                lines.push('\n');
            });
        }
        lines
    }

    /// The drop's work, removing the channel's registry root with `remove_registry` and telling
    /// `report_leftovers` each folder it had to leave, with why; `Err` lists what was left.
    fn clean_up(
        &self,
        remove_registry: &dyn Fn(&Env) -> std::io::Result<()>,
        report_leftovers: &dyn Fn(&Path, &[crate::cleanup::Leftover]),
    ) -> Result<(), Vec<String>> {
        crate::core::drain_channel(
            &self.env.pipe_name(),
            self.launched.load(Ordering::Relaxed),
            Arc::clone(&self.drain_counts),
        );
        if std::thread::panicking() {
            let lines = self.timing_lines();
            if !lines.is_empty() {
                eprintln!("lil-testkit: how long the core's steps took:\n{lines}");
            }
        }
        let mut left = Vec::new();
        let mut report = |path: &Path, entries: Vec<crate::cleanup::Leftover>| {
            report_leftovers(path, &entries);
            left.extend(
                entries
                    .iter()
                    .map(|(entry, e)| format!("{}: {e}", entry.display())),
            );
        };
        // `HKCU\Software\LILITH-test-<id>`, by its exact name (test channels only), and first:
        // the folders lead the sweep to it, so they stay while it does.
        if let Err(e) = remove_registry(&self.env) {
            report(
                &self.root,
                vec![(PathBuf::from(self.env.registry_root()), e)],
            );
            return Err(left);
        }
        let mut remove = |path: &Path| {
            if let Err(entries) = crate::cleanup::remove_tree(path, crate::cleanup::RETRY_FOR) {
                report(path, entries);
            }
        };
        remove(&self.root);
        // The Qt cache of this channel, `LILITH-test-<id>` in the real local app-data folder
        // (the OS's, not the environment's): by its exact name, nothing else, and reported
        // under its own path.
        let channel = self.env.channel().to_string();
        if let Some(id) = channel.strip_prefix("test-") {
            remove(
                &real_locations()
                    .local
                    .join(format!("{QT_CACHE_PREFIX}{id}")),
            );
        }
        if left.is_empty() { Ok(()) } else { Err(left) }
    }
}

impl Drop for TestEnv {
    /// Drains any core still serving this channel, for example one that `lil` started and this
    /// process holds no handle for, and waits up to 5 s for it to go (QA-041). Then removes the
    /// channel's registry root and, once that is gone, the temporary directory and this channel's
    /// Qt cache folder (`LILITH-test-<id>` in the real local app-data folder) with
    /// [`crate::cleanup::remove_tree`], retrying for up to 2 s while another handle still holds a
    /// file, and reports what it had to leave, each folder under its own path, on stderr and in
    /// [`crate::cleanup::leftovers_log`]. Never panics. After [`TestEnv::close`] it does nothing.
    fn drop(&mut self) {
        if !self.closed {
            let _ = self.clean_up(
                &lil_platform::desktop::remove_test_registry,
                &crate::cleanup::report_leftovers,
            );
        }
    }
}

/// How long ago a test registry root or folder must have been written before the sweep may remove
/// it: 6 times nextest's longest stop (`terminate-after` 120 s × 5), so no live test of any
/// worktree or test kit is that old.
pub const SWEEP_MIN_AGE: Duration = Duration::from_secs(60 * 60);

/// The folder name every `TestEnv` folder starts with.
const FOLDER_PREFIX: &str = "lil-testenv-";

/// The start of the name of a test channel's Qt cache folder in the real local app-data folder:
/// `LILITH-test-<id>`.
const QT_CACHE_PREFIX: &str = "LILITH-test-";

/// How many ids one sweep looks up at most, and after how many removed folders it begins no other
/// id, so that a temporary folder full of leftovers doesn't hold up the test whose process sweeps.
const SWEEP_LIMIT: usize = 40;

/// The leftovers log is renamed to `<log>.old`, and that copy cut to [`LOG_KEEP`] bytes, once the
/// log is over [`LOG_LIMIT`].
const LOG_LIMIT: u64 = 4 * 1024 * 1024;
const LOG_KEEP: u64 = 1024 * 1024;

/// How long after a sweep that got through everything the next one is due.
const SWEEP_EVERY: Duration = Duration::from_secs(10 * 60);

/// The file whose modification time is when the last sweep that ended began, and whose text is
/// the id it ended at (empty when it got through everything), in the system temporary folder.
const SWEEP_STAMP: &str = "lil-testkit-last-sweep";

/// The mutex that lets one process at a time sweep and trim the log.
pub const SWEEP_LOCK: &str = r"Local\LILITH-testenv-folder-sweep";

/// The real folders, resolved once from the known folders (never from the environment).
fn real_locations() -> &'static RealLocations {
    static REAL: OnceLock<RealLocations> = OnceLock::new();
    REAL.get_or_init(|| {
        RealLocations::from_system().expect("cannot resolve the real known folders")
    })
}

/// A folder a test may have left in one of [`leftover_dirs`], named `lil-testenv-*` or
/// `LILITH-test-*`.
#[derive(Debug, Clone)]
pub struct SweepEntry {
    pub path: PathBuf,
    pub is_dir: bool,
    /// When the folder was last written.
    pub modified: SystemTime,
}

impl SweepEntry {
    /// The channel id in its name, when it is one a `TestEnv` gives: the 8 lowercase hex
    /// characters before the random tail of `lil-testenv-[<label>-]<id>-<random>`, or all of
    /// `<id>` in `LILITH-test-<id>`.
    pub fn id(&self) -> Option<String> {
        swept_id(&self.path.file_name()?.to_string_lossy()).map(str::to_string)
    }
}

fn swept_id(name: &str) -> Option<&str> {
    fn hex8(s: &str) -> bool {
        s.len() == 8 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    }
    if let Some(rest) = name.strip_prefix(FOLDER_PREFIX) {
        let parts: Vec<&str> = rest.split('-').collect();
        let id = *parts.get(parts.len().checked_sub(2)?)?;
        return hex8(id).then_some(id);
    }
    name.strip_prefix(QT_CACHE_PREFIX).filter(|id| hex8(id))
}

/// The two folders tests leave theirs in, the system temporary folder and the real local app-data
/// folder. Each is searched for both names.
pub fn leftover_dirs() -> [PathBuf; 2] {
    [std::env::temp_dir(), real_locations().local.clone()]
}

/// The entries of `dirs` whose names have a test channel's id. One whose details can't be read
/// is given as a file, which no sweep removes.
///
/// # Errors
/// When one of `dirs` can't be listed.
pub fn folders_with_ids(dirs: &[PathBuf]) -> std::io::Result<Vec<SweepEntry>> {
    let mut entries = Vec::new();
    for dir in dirs {
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            if swept_id(&e.file_name().to_string_lossy()).is_none() {
                continue;
            }
            let meta = std::fs::symlink_metadata(e.path()).ok();
            let modified = meta.as_ref().and_then(|m| m.modified().ok());
            entries.push(SweepEntry {
                path: e.path(),
                is_dir: modified.is_some() && meta.is_some_and(|m| m.is_dir()),
                modified: modified.unwrap_or(SystemTime::UNIX_EPOCH),
            });
        }
    }
    Ok(entries)
}

/// Whether something last written at `written` is at least [`SWEEP_MIN_AGE`] old at `now` (a
/// time after `now` isn't).
fn is_old(written: SystemTime, now: SystemTime) -> bool {
    now.duration_since(written)
        .is_ok_and(|age| age >= SWEEP_MIN_AGE)
}

/// Whether a registry root is past the minimum age and names no owner that is `alive`.
fn is_left(root: &TestRegistryRoot, now: SystemTime, alive: &dyn Fn(&str) -> bool) -> bool {
    is_old(root.last_written, now) && !root.owner.as_deref().is_some_and(alive)
}

/// What [`sweep`] reads and removes, so that its rule can be checked over a fake one.
pub trait Leftovers {
    /// The registry root of the channel `test-<id>`; `None` only when there is none.
    ///
    /// # Errors
    /// When it is there, or may be, but can't be read.
    fn root(&self, id: &str) -> std::io::Result<Option<TestRegistryRoot>>;
    /// Whether `owner` still runs.
    fn alive(&self, owner: &str) -> bool;
    /// Removes the registry root of the channel `test-<id>`.
    ///
    /// # Errors
    /// When it is still there.
    fn remove_root(&self, id: &str) -> std::io::Result<()>;
    /// Removes a folder. What can't be removed is left for a later sweep, unreported.
    fn remove_folder(&self, path: &Path);
}

/// This PC's registry and folders.
struct RealLeftovers;

impl Leftovers for RealLeftovers {
    fn root(&self, id: &str) -> std::io::Result<Option<TestRegistryRoot>> {
        lil_platform::desktop::test_registry_root(id)
    }

    fn alive(&self, owner: &str) -> bool {
        owner_alive(owner)
    }

    fn remove_root(&self, id: &str) -> std::io::Result<()> {
        remove_root(id)
    }

    fn remove_folder(&self, path: &Path) {
        let _ = crate::cleanup::remove_tree(path, Duration::ZERO);
    }
}

/// Removes `HKCU\Software\LILITH-test-<id>`, by its exact name, through `remove_test_registry`,
/// which refuses anything but a test channel.
///
/// # Errors
/// When it can't be removed.
fn remove_root(id: &str) -> std::io::Result<()> {
    let scratch = std::env::temp_dir().join("lil-registry-sweep");
    let env = Env::with_roots(
        Channel::Test(id.to_string()),
        Roots {
            roaming: scratch.clone(),
            local: scratch.clone(),
            user_profile: scratch,
        },
        TEST_PIPE_SID.to_string(),
    );
    lil_platform::desktop::remove_test_registry(&env)
}

/// What a [`sweep`] has to say.
#[derive(Debug, Default)]
pub struct Swept {
    /// The last id it looked up, for the next sweep to begin after; empty when no id was left
    /// after it, so the round is complete.
    pub last: String,
    /// The registry roots it couldn't read or remove, with why.
    pub failed: Vec<(String, String)>,
}

/// Removes what tests killed before their drop left (nextest's `terminate-after`; a test that
/// ends removes its own): the folders among `entries`, and the registry root of each id they
/// name. Nothing is listed to find a root: `left` is asked for it by its exact name.
///
/// - A folder is a directory whose name has a test channel's id ([`SweepEntry::id`]). It goes
///   when it was last written at least [`SWEEP_MIN_AGE`] before `now` and its id's registry root
///   is gone. An id with no such old folder isn't looked up.
/// - A registry root goes when it was last written that long ago too and its owner isn't alive.
///   One that names no owner (an older test kit's) goes only when all folders with its id are
///   that old.
/// - The root goes before its folders, and while it stays, for whatever reason, they stay: a
///   sweep killed part-way, or a root that can't be read or removed, leaves what leads to it.
///
/// The ids have their turn in their order, from the first one after `after`. The sweep ends once
/// `limit` ids are looked up or `limit` folders removed (all of an id's go together), and the next
/// one goes on from there. A round is complete when a sweep gets past the highest id. So ids that
/// have to stay are passed by, once a round however many there are, and one that is new behind the
/// sweep waits for the next round.
pub fn sweep(
    entries: Vec<SweepEntry>,
    after: &str,
    now: SystemTime,
    limit: usize,
    left: &dyn Leftovers,
) -> Swept {
    let old = |folder: &&SweepEntry| is_old(folder.modified, now);
    let mut ids: BTreeMap<String, Vec<SweepEntry>> = BTreeMap::new();
    for entry in entries.into_iter().filter(|e| e.is_dir) {
        if let Some(id) = entry.id() {
            ids.entry(id).or_default().push(entry);
        }
    }
    ids.retain(|_, folders| folders.iter().any(|f| old(&f)));
    let turn = ids.range::<str, _>((Bound::Excluded(after), Bound::Unbounded));
    let mut swept = Swept::default();
    let mut last = after;
    let mut removed = 0;
    for (looked_up, (id, folders)) in turn.enumerate() {
        if looked_up >= limit || removed >= limit {
            swept.last = last.to_string();
            break;
        }
        last = id;
        let root_gone = left.root(id).and_then(|root| match root {
            None => Ok(true),
            Some(root)
                if is_left(&root, now, &|owner| left.alive(owner))
                    && (root.owner.is_some() || folders.iter().all(|f| old(&f))) =>
            {
                left.remove_root(id).map(|()| true)
            }
            Some(_) => Ok(false),
        });
        match root_gone {
            Ok(true) => {
                for folder in folders.iter().filter(old) {
                    removed += 1;
                    left.remove_folder(&folder.path);
                }
            }
            Ok(false) => {}
            Err(e) => {
                let key = format!(r"HKCU\Software\{}-test-{id}", names::APP_NAME);
                swept.failed.push((key, e.to_string()));
            }
        }
    }
    swept
}

/// The ids of the registry `roots` that no sweep finds any more and nothing uses: none of
/// `folders` has the id, the root is past the minimum age, and no owner of it is `alive`.
pub fn orphaned_roots(
    roots: &[TestRegistryRoot],
    folders: &[SweepEntry],
    now: SystemTime,
    alive: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    without_folder(roots, folders)
        .filter(|root| is_left(root, now, alive))
        .map(|root| root.id.clone())
        .collect()
}

fn without_folder<'a>(
    roots: &'a [TestRegistryRoot],
    folders: &[SweepEntry],
) -> impl Iterator<Item = &'a TestRegistryRoot> {
    let with_folder: HashSet<String> = folders.iter().filter_map(SweepEntry::id).collect();
    roots
        .iter()
        .filter(move |root| !with_folder.contains(&root.id))
}

/// What [`orphaned_keys`] found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct OrphanedKeys {
    /// How many test keys there are, and how many more can't be read (never removed).
    pub readable: usize,
    pub unreadable: usize,
    /// How many of the readable ones no folder names.
    pub without_folder: usize,
    /// The ids of the [`orphaned_roots`] among those.
    pub orphans: Vec<String>,
    /// The ids of the orphans that couldn't be removed, with why.
    pub failed: Vec<(String, String)>,
}

/// `lil-test-keys`: finds the test keys directly below `HKCU\<parent>` that no folder in `dirs`
/// names ([`orphaned_roots`], at `now`), and with `remove` removes them. Every key it reads or
/// removes is below `parent`.
///
/// # Errors
/// When `parent` or one of `dirs` can't be listed; nothing is removed then.
pub fn orphaned_keys(
    parent: &str,
    dirs: &[PathBuf],
    now: SystemTime,
    remove: bool,
) -> std::io::Result<OrphanedKeys> {
    use lil_platform::desktop::{remove_test_registry_root, test_registry_roots};
    // The roots first, so that a test that starts in between is seen with its folder.
    let (roots, unreadable) = test_registry_roots(parent)?;
    let folders = folders_with_ids(dirs)?;
    let mut found = OrphanedKeys {
        readable: roots.len(),
        unreadable,
        without_folder: without_folder(&roots, &folders).count(),
        orphans: orphaned_roots(&roots, &folders, now, &owner_alive),
        failed: Vec::new(),
    };
    for id in found.orphans.iter().filter(|_| remove) {
        if let Err(e) = remove_test_registry_root(parent, id) {
            found.failed.push((id.clone(), e.to_string()));
        }
    }
    Ok(found)
}

/// Runs `sweep` for the first `TestEnv` of a process, unless the stamp in `stamp_dir` says a
/// sweep that got through everything began less than [`SWEEP_EVERY`] ago, so that not every test
/// waits for one. One process at a time sweeps: one that finds the mutex `lock` taken skips it and
/// doesn't wait.
///
/// `sweep` gets the id the last one ended at (empty when that got through everything or isn't
/// known) and gives the id it ended at itself, or an empty text when it got through everything.
/// The stamp is written then, so the next process makes up for a sweep that failed or was killed.
/// A stamp from the future (a clock set back) counts as old, and one that can't be read or written
/// as none: nothing here fails a test.
pub fn sweep_when_due(
    lock: &str,
    stamp_dir: &Path,
    clock: impl Fn() -> SystemTime,
    sweep: &dyn Fn(&str) -> std::io::Result<String>,
) {
    use lil_platform::named_mutex::{Taken, try_lock};
    let Ok(Taken::Acquired(_lock) | Taken::Abandoned(_lock)) = try_lock(lock) else {
        return;
    };
    let stamp = stamp_dir.join(SWEEP_STAMP);
    let now = clock();
    let ended_at = std::fs::read_to_string(&stamp).unwrap_or_default();
    let last = std::fs::metadata(&stamp).and_then(|m| m.modified());
    if ended_at.is_empty()
        && last.is_ok_and(|last| {
            now.duration_since(last)
                .is_ok_and(|since| since < SWEEP_EVERY)
        })
    {
        return;
    }
    match sweep(&ended_at) {
        Ok(ended_at) => {
            let _ = std::fs::File::create(&stamp).and_then(|mut f| {
                f.write_all(ended_at.as_bytes())?;
                f.set_modified(now)
            });
        }
        Err(e) => eprintln!("the sweep of what killed tests left failed: {e}"),
    }
}

/// The [`sweep`] of this PC, and the trim of the leftovers log. Folders it can't remove are never
/// reported: the leftovers log is for tests' folders.
fn sweep_leftovers(after: &str) -> std::io::Result<String> {
    let _ = trim_log(&crate::cleanup::leftovers_log(), LOG_LIMIT, LOG_KEEP);
    let entries = folders_with_ids(&leftover_dirs())?;
    let swept = sweep(
        entries,
        after,
        SystemTime::now(),
        SWEEP_LIMIT,
        &RealLeftovers,
    );
    for (key, e) in swept.failed {
        eprintln!("the sweep could not read or remove the leftover test key {key}: {e}");
    }
    Ok(swept.last)
}

/// When the log at `path` is longer than `over` bytes, renames it to `<path>.old` (replacing an
/// earlier one) and cuts that copy to its last `keep` bytes, from the start of a line; `true`
/// when it did. The rename comes first, so a report that opens the log after it starts a fresh
/// one at `path`. One that opened it before still writes into the copy, and is lost when that is
/// cut after it was read.
///
/// # Errors
/// When the log can't be read or renamed.
pub fn trim_log(path: &Path, over: u64, keep: u64) -> std::io::Result<bool> {
    use std::io::{Seek as _, SeekFrom};
    if std::fs::metadata(path)?.len() <= over {
        return Ok(false);
    }
    let mut old = path.as_os_str().to_owned();
    old.push(".old");
    let old = PathBuf::from(old);
    std::fs::rename(path, &old)?;
    let mut file = std::fs::File::open(&old)?;
    let len = file.metadata()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(keep)))?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail)?;
    drop(file);
    // From the start of a line: drop the cut one.
    let from = tail
        .iter()
        .position(|b| *b == b'\n')
        .map_or(tail.len(), |i| i + 1);
    // Through a temporary file and a rename, so a kill part-way leaves the earlier copy whole.
    let mut cut = old.as_os_str().to_owned();
    cut.push(".cut");
    let cut = PathBuf::from(cut);
    std::fs::write(&cut, &tail[from..])?;
    std::fs::rename(&cut, &old).inspect_err(|_| {
        let _ = std::fs::remove_file(&cut);
    })?;
    Ok(true)
}

/// This process as a test registry root's owner: `<pid>:<creation FILETIME>`, or `None` when
/// its start time can't be read.
pub fn process_owner() -> Option<String> {
    use lil_platform::process::{ProcessInspector as _, SystemInspector};
    static OWNER: OnceLock<Option<String>> = OnceLock::new();
    OWNER
        .get_or_init(|| {
            let pid = std::process::id();
            let started = SystemInspector.started(pid).ok()?;
            Some(format!("{pid}:{started}"))
        })
        .clone()
}

/// Whether `owner` ([`process_owner`]'s form) is a process that still runs: one with that pid,
/// not exited, created at that time (so a reused pid isn't taken for it). Anything that can't
/// be read or parsed counts as not running.
pub fn owner_alive(owner: &str) -> bool {
    use lil_platform::process::{ProcessInspector as _, SystemInspector, open};
    let Some((pid, started)) = owner.split_once(':') else {
        return false;
    };
    let (Ok(pid), Ok(started)) = (pid.parse::<u32>(), started.parse::<u64>()) else {
        return false;
    };
    open(pid).is_ok_and(|p| matches!(p.exit_code(), Ok(None)))
        && SystemInspector.started(pid).is_ok_and(|s| s == started)
}

/// 8 lowercase hex characters, distinct per call within a process and random across processes.
/// Lowercase only: Windows paths, registry keys and pipe names are case-insensitive, so mixed
/// case ids could collide.
fn unique_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let h = RandomState::new().hash_one((std::process::id(), n));
    format!("{:08x}", h as u32)
}

/// How long one [`TestEnv::lil`] run may take before `lil` is killed and the test fails. A hang
/// guard, never a measurement (QA-031). It is a constant rather than test-params.toml's `e2e_s`
/// (300 s): that value is nextest's own stop for the whole test, so a per-call guard must fire
/// well before it. 120 s covers the client's longest wait (a 60 s start cap, `lil core stop`'s
/// default 60 s).
const LIL_DEADLINE: Duration = Duration::from_secs(120);
/// How long to wait for `lil`'s pipes to close once it has exited or been killed. They close
/// at once unless another process holds them.
const PIPE_GRACE: Duration = Duration::from_secs(10);
/// Pause between checks of whether `lil` has exited.
const POLL: Duration = Duration::from_millis(10);

/// A child's output pipe, read to its end on a thread of its own. What arrived so far stays
/// readable even while the pipe is still open.
struct Captured {
    bytes: Arc<Mutex<Vec<u8>>>,
    closed: mpsc::Receiver<()>,
}

impl Captured {
    fn read(pipe: Option<impl Read + Send + 'static>) -> Captured {
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let (done, closed) = mpsc::channel();
        let sink = Arc::clone(&bytes);
        std::thread::spawn(move || {
            if let Some(mut pipe) = pipe {
                let mut chunk = [0_u8; 8192];
                while let Ok(n) = pipe.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    sink.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .extend_from_slice(&chunk[..n]);
                }
            }
            let _ = done.send(());
        });
        Captured { bytes, closed }
    }

    /// True once the pipe has closed (now or within `within`).
    fn wait_closed(&self, within: Duration) -> bool {
        match self.closed.recv_timeout(within) {
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => true,
            Err(mpsc::RecvTimeoutError::Timeout) => false,
        }
    }

    fn text(&self) -> String {
        text_of(&self.bytes)
    }
}

fn text_of(bytes: &Mutex<Vec<u8>>) -> String {
    String::from_utf8_lossy(&bytes.lock().unwrap_or_else(PoisonError::into_inner)).into_owned()
}

/// A database lock held until dropped ([`TestEnv::lock_db`]).
pub struct DbLock {
    _conn: rusqlite::Connection,
}

/// A `lil` (or other child) started by [`TestEnv::lil_spawn`]. Its stdout arrives line by line
/// through [`LilChild::stdout_lines`]; its stderr is drained on a thread, so the child never
/// blocks on a full pipe, and every panic here carries what it printed there. Dropping it kills
/// the child if it still runs and waits for it.
pub struct LilChild {
    child: Child,
    what: String,
    lines: StdoutLines,
    stderr: Captured,
    /// Open only for [`TestEnv::lil_spawn_answering`].
    stdin: Option<std::process::ChildStdin>,
}

/// [`LilChild`]'s stdout lines: `None` once stdout has closed.
struct StdoutLines {
    rx: mpsc::Receiver<String>,
    what: String,
    stderr: Arc<Mutex<Vec<u8>>>,
}

impl Iterator for StdoutLines {
    type Item = String;

    /// The next line, without its line ending.
    ///
    /// # Panics
    /// If none arrives within 30 s (a failure deadline, never a measurement); the message
    /// carries the child's stderr so far.
    fn next(&mut self) -> Option<String> {
        match self.rx.recv_timeout(SPAWN_LINE_DEADLINE) {
            Ok(line) => Some(line),
            Err(mpsc::RecvTimeoutError::Disconnected) => None,
            Err(mpsc::RecvTimeoutError::Timeout) => panic!(
                "no stdout line from `{}` within {SPAWN_LINE_DEADLINE:?}\nstderr so far: {}",
                self.what,
                text_of(&self.stderr)
            ),
        }
    }
}

impl LilChild {
    /// Starts `cmd` with stdin empty (or, `answering`, piped) and stdout and stderr piped.
    pub(crate) fn spawn(cmd: &mut Command, what: String, answering: bool) -> LilChild {
        let mut child = cmd
            .stdin(if answering {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("cannot start `{what}`: {e}"));
        let stderr = Captured::read(child.stderr.take());
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let Some(stdout) = stdout else { return };
            for line in std::io::BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let lines = StdoutLines {
            rx,
            what: what.clone(),
            stderr: Arc::clone(&stderr.bytes),
        };
        LilChild {
            child,
            what,
            lines,
            stderr,
            stdin,
        }
    }

    /// Types `line` and a line end on the child's stdin.
    ///
    /// # Panics
    /// If stdin isn't open ([`TestEnv::lil_spawn_answering`]) or can't be written.
    pub fn answer(&mut self, line: &str) {
        let stdin = self
            .stdin
            .as_mut()
            .expect("stdin is open: lil_spawn_answering");
        stdin
            .write_all(format!("{line}\n").as_bytes())
            .and_then(|()| stdin.flush())
            .unwrap_or_else(|e| panic!("cannot answer `{}`: {e}", self.what));
    }

    /// The child's stdout, line by line; it ends when stdout closes. Each `next` panics if no
    /// line arrives within 30 s, with the child's stderr in the message.
    pub fn stdout_lines(&mut self) -> &mut dyn Iterator<Item = String> {
        &mut self.lines
    }

    /// What the child wrote to stderr so far.
    pub fn stderr_so_far(&self) -> String {
        self.stderr.text()
    }

    /// The child's process id.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// The exit code once the child has exited (-1 if it ended without one), or `None` if it
    /// still runs after `within`, a failure deadline.
    ///
    /// # Panics
    /// If waiting fails; the message carries the child's stderr.
    pub fn wait(&mut self, within: Duration) -> Option<i32> {
        let deadline = Instant::now() + within;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => return Some(status.code().unwrap_or(-1)),
                Ok(None) => {}
                Err(e) => panic!(
                    "waiting for `{}` failed: {e}\nstderr so far: {}",
                    self.what,
                    self.stderr_so_far()
                ),
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(POLL);
        }
    }
}

impl Drop for LilChild {
    /// Kills the child if it still runs, then waits for it. Never panics.
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// How long [`LilChild::stdout_lines`] waits for a line before it fails the test.
const SPAWN_LINE_DEADLINE: Duration = Duration::from_secs(30);

#[cfg(test)]
mod tests {
    use super::*;
    use lil_platform::{Channel, Env, RealLocations, Roots, parse_registered_workspaces};
    use std::ffi::OsString;

    #[test] // spec: QA-040
    fn testenv_paths_are_under_tempdir() {
        let t = TestEnv::new();
        let base = t.root().to_path_buf();
        for p in [
            t.env.data_dir(),
            t.env.local_dir(),
            t.env.logs_dir(),
            t.env.claude_profiles_dir(),
            t.env.claude_default_profile_dir(),
        ] {
            assert!(
                p.starts_with(&base),
                "{} not under {}",
                p.display(),
                base.display()
            );
        }
        assert!(matches!(t.env.channel(), Channel::Test(_)));
    }

    #[test] // spec: QA-040
    fn testenv_ids_are_lowercase_alphanumeric_and_distinct() {
        let a = TestEnv::new();
        let b = TestEnv::new();
        let id = |t: &TestEnv| match t.env.channel() {
            Channel::Test(id) => id.clone(),
            other => panic!("not a test channel: {other}"),
        };
        for t in [&a, &b] {
            let id = id(t);
            assert_eq!(id.len(), 8);
            assert!(
                id.bytes()
                    .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase()),
                "{id}"
            );
        }
        assert_ne!(id(&a), id(&b));
        assert_ne!(a.env.data_dir(), b.env.data_dir());
    }

    #[test] // spec: QA-040
    #[should_panic(expected = "real LILITH location")]
    fn guard_panics_on_real_appdata() {
        let _t = TestEnv::new(); // arms the guard
        let real = RealLocations::from_system().expect("known folders");
        let roots = Roots {
            roaming: real.roaming.clone(),
            local: real.local.clone(),
            user_profile: real.local.clone(),
        };
        let env = Env::with_roots(Channel::Test("abcd1234".into()), roots, "S-1".into());
        let _ = env.data_dir();
    }

    #[test] // spec: QA-040
    #[should_panic(expected = "real LILITH location")]
    fn guard_panics_on_stable_channel_in_tests() {
        let t = TestEnv::new();
        let roots = Roots {
            roaming: t.root().join("r"),
            local: t.root().join("l"),
            user_profile: t.root().join("u"),
        };
        // Built from explicit roots it builds, and trips at its first real name: the stable
        // registry root is the same whatever the roots.
        let _ = Env::with_roots(Channel::Stable, roots, "S-1".into()).registry_root();
    }

    #[test] // spec: QA-040
    fn registry_and_credentials_are_test_scoped() {
        let t = TestEnv::new();
        assert!(
            t.env
                .registry_root()
                .starts_with(r"HKCU\Software\LILITH-test-")
        );
        assert!(t.env.credential_prefix().starts_with("LILITH-test-"));
        assert!(t.env.pipe_name().contains("-test-"));
        assert!(t.env.notification_aumid().starts_with("LILITH.Suite.Test-"));
    }

    #[test] // spec: QA-040
    fn child_env_names_test_channel_root_and_parent() {
        let t = TestEnv::new();
        let vars = t.child_env();
        let get = |name: &str| {
            let found: Vec<&OsString> = vars
                .iter()
                .filter(|(k, _)| k == name)
                .map(|(_, v)| v)
                .collect();
            assert_eq!(found.len(), 1, "{name} in {vars:?}");
            found[0].clone()
        };
        assert_eq!(
            get("LIL_CHANNEL"),
            OsString::from(t.env.channel().to_string())
        );
        assert!(get("LIL_CHANNEL").to_string_lossy().starts_with("test-"));
        assert_eq!(get("LIL_TEST_ROOT"), t.root().as_os_str());
        assert_eq!(
            get("LIL_TEST_PARENT_PID"),
            OsString::from(std::process::id().to_string())
        );
        assert_eq!(get("LIL_TEST_DOCTOR_STDIN"), OsString::from("1"));
        assert_eq!(
            get("LIL_TEST_GIT_VERSIONS"),
            OsString::from(PASSING_GIT_VERSIONS)
        );
        assert_eq!(
            get("LIL_TEST_RESTIC_EXE"),
            ensure_built().test_restic.as_os_str()
        );
        assert_eq!(
            get("LIL_TEST_RESTIC_PIN"),
            OsString::from(crate::files::sha256_file(&ensure_built().test_restic))
        );
        // The three channel variables, the two test overrides and the stand-in restic come
        // first; the git isolation follows them.
        assert_eq!(vars.len(), 7 + t.git_env().len(), "{vars:?}");
        assert_eq!(&vars[7..], t.git_env().as_slice(), "{vars:?}");

        // A child given these variables resolves the same isolated folders.
        let child = Env::from_vars("dev", &|name| {
            vars.iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.to_string_lossy().into_owned())
        })
        .expect("a child Env from child_env");
        assert_eq!(child.channel(), t.env.channel());
        assert_eq!(child.data_dir(), t.env.data_dir());
        assert_eq!(child.local_dir(), t.env.local_dir());
        assert_eq!(child.pipe_name(), t.env.pipe_name());
    }

    #[test] // spec: QA-040
    fn with_label_keeps_spaces_and_non_ascii() {
        let t = TestEnv::with_label("Ünïcödé space");
        let root = t.root().to_string_lossy().into_owned();
        assert!(root.contains("Ünïcödé space"), "{root}");
        assert!(t.root().join("roaming").is_dir());
        assert!(t.env.data_dir().starts_with(t.root()));
    }

    /// The new `suite.toml` wins whenever it exists, even with a legacy one beside it (R4).
    #[test] // spec: CORE-007, ARCH-090
    fn suite_toml_prefers_the_new_file() {
        let t = TestEnv::new();
        let new = t.env.suite_toml();
        let legacy = t.env.legacy_data_dir().join("suite.toml");
        assert_ne!(new, legacy);
        assert!(new.starts_with(t.root()) && legacy.starts_with(t.root()));
        // Neither exists: the new name (the file a write creates).
        assert_eq!(t.env.suite_toml_to_read(), new);
        for (file, text) in [
            (&legacy, "default_workspace = 'legacy'\n"),
            (&new, "x = 1\n"),
        ] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        assert_eq!(t.env.suite_toml_to_read(), new);
        // Writes never name the legacy file.
        assert_eq!(t.env.suite_toml(), new);
    }

    /// With only the legacy `suite.toml` there, it is the one read (R4), from the legacy folder
    /// of the same channel.
    #[test] // spec: CORE-007, ARCH-090
    fn suite_toml_reads_the_legacy_file_when_the_new_one_is_missing() {
        let t = TestEnv::new();
        let legacy = t.env.legacy_data_dir().join("suite.toml");
        let channel = t.env.channel().to_string();
        assert_eq!(
            legacy
                .parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_string_lossy(),
            format!("{}-{channel}", lil_platform::names::LEGACY_APP_NAME)
        );
        std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        std::fs::write(&legacy, "default_workspace = 'legacy'\n").unwrap();
        assert_eq!(t.env.suite_toml_to_read(), legacy);
        assert!(!t.env.suite_toml().exists());
        assert!(!t.env.data_dir().exists(), "reading created the new folder");
    }

    #[test] // spec: QA-040
    fn make_and_register_workspace_writes_suite_toml() {
        let t = TestEnv::with_label("Ünïcödé space");
        let a = t.make_workspace("alpha");
        let b = t.make_workspace("beta");
        assert_eq!(a, t.root().join("ws-alpha"));
        assert_eq!(
            std::fs::read_to_string(a.join("lilith.yaml")).unwrap(),
            "name: alpha
"
        );
        t.register_workspace(&a, false);
        t.register_workspace(&b, true);
        t.register_workspace(&a, false); // registering twice keeps one entry
        let text = std::fs::read_to_string(t.env.suite_toml()).unwrap();
        // Default first, then the listed paths in order, without repeats.
        assert_eq!(
            parse_registered_workspaces(&text),
            vec![b.clone(), a.clone()]
        );
        let table: toml::Table = text.parse().unwrap();
        assert_eq!(
            table["default_workspace"].as_str(),
            Some(b.to_str().unwrap())
        );
        assert_eq!(table["workspaces"].as_array().unwrap().len(), 2, "{text}");
    }

    #[test] // spec: QA-040
    fn write_state_db_version_sets_user_version_and_journal_mode() {
        let t = TestEnv::new();
        let read = |path: &Path| -> (i64, String) {
            let db = rusqlite::Connection::open(path).unwrap();
            let v: i64 = db
                .query_row("PRAGMA user_version", [], |r| r.get(0))
                .unwrap();
            let mode: String = db
                .query_row("PRAGMA journal_mode", [], |r| r.get(0))
                .unwrap();
            (v, mode)
        };
        // The parent folder does not exist yet (ruling P13).
        let wal = t.env.suite_state_db();
        assert!(!wal.parent().unwrap().exists());
        t.write_state_db_version(&wal, 7, true);
        assert_eq!(read(&wal), (7, "wal".to_string()));

        let plain = t.root().join("nested").join("deeper").join("state.db");
        t.write_state_db_version(&plain, -3, false);
        assert_eq!(read(&plain), (-3, "delete".to_string()));
    }

    fn is_read_only(path: &Path) -> bool {
        std::fs::metadata(path).unwrap().permissions().readonly()
    }

    fn set_read_only(path: &Path) {
        let mut permissions = std::fs::metadata(path).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(path, permissions).unwrap();
    }

    #[test] // spec: QA-040
    fn drop_removes_sealed_read_only_files_and_junctions_without_following_them() {
        // A folder outside the TestEnv that a junction inside it points to, holding a
        // read-only file that must stay exactly as it is.
        let outside = tempfile::Builder::new()
            .prefix("lil-testkit-junction-target-")
            .tempdir()
            .unwrap();
        let kept = outside.path().join("kept.txt");
        std::fs::write(&kept, "outside").unwrap();
        set_read_only(&kept);

        let t = TestEnv::with_label("Ünïcödé space");
        let root = t.root().to_path_buf();
        // A sealed version: read-only files in a read-only folder.
        let sealed = t
            .make_workspace("sealed")
            .join("projects")
            .join("sketchbook")
            .join("assets")
            .join("crane")
            .join("v1.0.0");
        std::fs::create_dir_all(&sealed).unwrap();
        for name in ["crane.png", "manifest.snapshot.json"] {
            std::fs::write(sealed.join(name), name).unwrap();
            set_read_only(&sealed.join(name));
        }
        set_read_only(&sealed);
        // A junction from inside the root to the outside folder.
        let link = root.join("ws-sealed").join("linked");
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(outside.path())
            .output()
            .unwrap();
        assert!(made.status.success(), "mklink /J: {made:?}");
        assert!(
            link.join("kept.txt").is_file(),
            "the junction does not resolve"
        );
        assert!(is_read_only(&sealed.join("crane.png")));

        drop(t);

        assert!(!root.exists(), "{} was left behind", root.display());
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "outside");
        assert!(
            is_read_only(&kept),
            "the read-only flag was cleared through the junction"
        );
    }

    /// The folder's name is all that leads a sweep to the channel's registry root, so it stays
    /// while the root does, and is reported.
    #[test] // spec: QA-038
    fn a_registry_root_that_cannot_be_removed_keeps_its_folder() {
        let t = TestEnv::new();
        let reported = std::cell::RefCell::new(Vec::new());
        let left = t
            .clean_up(
                &|_| Err(std::io::Error::other("access denied")),
                &|path, _| {
                    reported.borrow_mut().push(path.to_path_buf());
                },
            )
            .unwrap_err();
        assert_eq!(reported.take(), [t.root()]);
        assert!(t.root().join("local").is_dir(), "the folder went");
        assert_eq!(left.len(), 1, "{left:?}");
        assert!(left[0].starts_with(&t.env.registry_root()), "{left:?}");
        let root = t.root().to_path_buf();
        t.close().unwrap();
        assert!(!root.exists());
    }

    /// A step that never ends is what the timing lines are for: a failed test prints that it
    /// began, and no end.
    #[test] // spec: QA-031
    fn a_stuck_step_is_printed_as_started() {
        let t = TestEnv::new();
        lil_platform::timing::keep_on_this_thread();
        let step = std::future::pending::<()>();
        let mut stuck = std::pin::pin!(lil_platform::timing::timed("git", "ls-files", step));
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(stuck.as_mut().poll(&mut cx).is_pending());
        let lines = t.timing_lines();
        assert_eq!(lines.lines().count(), 1, "{lines}");
        assert!(lines.contains("ls-files") && lines.contains("\"started\":true"));
    }

    #[test] // spec: QA-040
    fn second_testenv_does_not_trip_the_guard() {
        let _a = TestEnv::new();
        let b = TestEnv::new();
        let _ = b
            .env
            .workspace_local_dir(b.root())
            .expect("same-volume workspace");
    }

    /// A fresh `TestEnv` with no core on its channel: the drop probes the pipe once and makes
    /// no hello attempt (checked through the drop's own counters, not a timer).
    #[test] // spec: QA-041
    fn drop_without_a_core_returns_without_waiting() {
        let t = TestEnv::new();
        let counts = Arc::clone(&t.drain_counts);
        drop(t);
        assert_eq!(counts.probes.load(Ordering::Relaxed), 1);
        assert_eq!(counts.retries.load(Ordering::Relaxed), 0);
        assert_eq!(counts.hellos.load(Ordering::Relaxed), 0);
    }

    /// After this env launched a `lil` or a core, a pipe that is not there yet gets the short
    /// retry (it may still be starting); with none there, still no hello.
    #[test] // spec: QA-041
    fn drop_after_a_launch_retries_a_missing_pipe() {
        let t = TestEnv::new();
        t.launched.store(true, Ordering::Relaxed);
        let counts = Arc::clone(&t.drain_counts);
        drop(t);
        assert_eq!(counts.probes.load(Ordering::Relaxed), 1);
        assert_eq!(counts.retries.load(Ordering::Relaxed), 1);
        assert_eq!(counts.hellos.load(Ordering::Relaxed), 0);
    }

    /// Set in the helper child's environment: `helper_print_env` prints the variables below.
    const PRINT_ENV_ENV: &str = "LIL_TESTKIT_HELPER_PRINT_ENV";
    /// The variables `helper_print_env` reports.
    const PRINTED_VARS: &[&str] = &["GIT_DIR", "GIT_CONFIG_PARAMETERS", "LIL_CHANNEL", "HOME"];

    /// With `PRINT_ENV_ENV` set, prints `<name>=<value>` or `<name> unset` for each of
    /// `PRINTED_VARS`; otherwise does nothing.
    #[test]
    fn helper_print_env() {
        if std::env::var_os(PRINT_ENV_ENV).is_none() {
            return;
        }
        for name in PRINTED_VARS {
            match std::env::var_os(name) {
                Some(value) => println!("{name}={}", value.to_string_lossy()),
                None => println!("{name} unset"),
            }
        }
    }

    /// A child given this channel's environment never sees a `GIT_DIR` or
    /// `GIT_CONFIG_PARAMETERS` from the test's own environment (here set on the `Command`,
    /// which stands in for an inherited one), so a `lil`, the core it starts and their `git`
    /// runs never act on another repository.
    #[test] // spec: QA-038
    fn lil_children_do_not_inherit_git_dir() {
        let t = TestEnv::new();
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["env::tests::helper_print_env", "--exact", "--nocapture"])
            .env("GIT_DIR", t.root().join("elsewhere").join(".git"))
            .env("GIT_CONFIG_PARAMETERS", "'core.autocrlf'='true'");
        t.apply_child_env(&mut cmd);
        cmd.env(PRINT_ENV_ENV, "1");
        let mut child = LilChild::spawn(&mut cmd, "helper".to_string(), false);
        let lines: Vec<String> = child.stdout_lines().collect();
        assert_eq!(child.wait(Duration::from_secs(30)), Some(0));
        for want in [
            "GIT_DIR unset".to_string(),
            "GIT_CONFIG_PARAMETERS unset".to_string(),
            format!("LIL_CHANNEL={}", t.env.channel()),
            format!("HOME={}", t.root().join("profile").display()),
        ] {
            assert!(lines.contains(&want), "no `{want}` in {lines:?}");
        }
        for var in LEAKY_GIT_VARS {
            assert!(
                !t.child_env().iter().any(|(k, _)| k == var),
                "{var} must be removed, never set"
            );
        }
    }

    #[test] // spec: QA-041
    fn lil_child_is_killed_on_drop() {
        // The test binary is the long-running child (ruling P6), started as `lil_spawn` starts
        // `lil`, with output piped.
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args([crate::core::HELPER_SLEEP_TEST, "--exact", "--nocapture"])
            .env(crate::core::HELPER_SLEEP_ENV, "1");
        let mut child = LilChild::spawn(&mut cmd, "helper".to_string(), false);
        let probe = lil_platform::process::open(child.pid()).expect("open the helper");
        assert_eq!(
            probe.exit_code().unwrap(),
            None,
            "the helper exited by itself"
        );
        assert_eq!(child.wait(Duration::ZERO), None);

        drop(child);

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        // Drop already waited; the deadline only bounds a failure.
        let code = rt
            .block_on(async { tokio::time::timeout(Duration::from_secs(10), probe.wait()).await })
            .expect("the helper still runs after its LilChild was dropped")
            .unwrap();
        assert_eq!(code, 1, "TerminateProcess exit code");
    }

    /// Set in the helper child's environment: `helper_print_lines` prints and returns.
    const PRINT_ENV: &str = "LIL_TESTKIT_HELPER_PRINT";

    /// With `PRINT_ENV` set, prints one line to stdout and one to stderr; otherwise does
    /// nothing.
    #[test]
    fn helper_print_lines() {
        if std::env::var_os(PRINT_ENV).is_some() {
            println!("out-line Ünïcödé space");
            eprintln!("err-line Ünïcödé space");
        }
    }

    #[test] // spec: QA-056
    fn lil_child_reads_stdout_lines_and_drains_stderr() {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["env::tests::helper_print_lines", "--exact", "--nocapture"])
            .env(PRINT_ENV, "1");
        let mut child = LilChild::spawn(&mut cmd, "helper".to_string(), false);
        let lines: Vec<String> = child.stdout_lines().collect();
        assert!(
            lines.iter().any(|l| l == "out-line Ünïcödé space"),
            "{lines:?}"
        );
        assert_eq!(child.wait(Duration::from_secs(30)), Some(0));
        // The stderr thread may finish just after the exit; wait for the pipe to close.
        assert!(child.stderr.wait_closed(Duration::from_secs(30)));
        let stderr = child.stderr_so_far();
        assert!(stderr.contains("err-line Ünïcödé space"), "{stderr}");
        assert!(!stderr.contains("out-line"), "{stderr}");
    }
}
