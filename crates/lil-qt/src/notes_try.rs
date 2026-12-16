//! "Try this build" (QA-096; P4e-R10; Appendix K, "In the app"), Qt-free: the runner's own build
//! of the image app, started beside the running app on a test channel of its own. The bridge's
//! `NotesBridge.tryBuild(id)` serves it to QML.
//!
//! The runner's build is lil-notes' (`lil_notes::runner_exe`, `RunnerPaths::exe`), and it is
//! tried only while the runner's build folder holds the note's build (`Store::build_holds`,
//! which the bridge checks at the click); nothing here builds its path.
//!
//! P4e-R10 (the owner's choice, 2026-12-15): nothing is stopped. The tried build runs on
//! [`try_channel`] (`test-try-<id without dn_>`) with the test root [`try_root`], made empty at
//! each start, both handed over only as `LIL_CHANNEL` and `LIL_TEST_ROOT` (lil-platform's
//! `Env::from_vars`, the way the tests start a real app on a test channel). Its core then starts
//! from the runner's folder on that channel, so the core's own-folder trust holds, and it sees
//! none of the owner's workspaces, projects or settings. The root is in the temporary folder: the
//! test guard refuses a test root inside the channel's own folders, where the notes are.
//!
//! A second start while that build still runs leaves its root as it is: the build's own
//! single-instance guard (APP-013) hands it to the window already open. A root that can't be
//! emptied (its core still closing) is refused in words; that core leaves about 30 s after its
//! window closes ([`TRY_IDLE_SECS`]). Each click also removes the other `lil-try-*` roots no
//! running try uses, skipping any that can't go; the app does all this, and the start, on a
//! thread of its own ([`Tries::try_later`]). The start is a parameter, so a test
//! checks what would start without starting anything; [`start_detached`] is the real one:
//! detached, with no console.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use lil_notes::NoteId;
use lil_platform::process::{ProcessHandle, SpawnRequest, spawn_detached};
use lil_platform::process_env::{ENV_CHANNEL, ENV_TEST_IDLE_SECS, ENV_TEST_ROOT};

/// The test channel a note's tried build runs on: `test-try-<the id without dn_>`.
pub fn try_channel(id: &NoteId) -> String {
    format!("test-try-{}", bare(id))
}

/// The tried build's test root in `temp` (the temporary folder): `lil-try-<the id without dn_>`.
pub fn try_root(temp: &Path, id: &NoteId) -> PathBuf {
    temp.join(format!("{ROOT_PREFIX}{}", bare(id)))
}

fn bare(id: &NoteId) -> &str {
    id.as_str().strip_prefix("dn_").unwrap_or(id.as_str())
}

/// How long the tried build's core stays after its last client, in seconds
/// (`LIL_TEST_IDLE_SECS`, which only a test channel's core reads: `Env::test_overrides`), so its
/// root is free again soon after its window closes.
pub const TRY_IDLE_SECS: &str = "30";

/// The prefix of a tried build's test root in the temporary folder ([`try_root`]).
const ROOT_PREFIX: &str = "lil-try-";

/// What starts the runner's app `exe` on the test `channel` with the test `root`: no arguments,
/// only `LIL_CHANNEL`, `LIL_TEST_ROOT` and `LIL_TEST_IDLE_SECS` ([`TRY_IDLE_SECS`]) added. The
/// note's text never reaches it, and this app's environment reaches it without the variables the
/// runner takes out of what it starts (`lil_notes::claude::removed_vars`) and without any other
/// `LIL_*` variable of this app's (M-9).
pub fn request(exe: &Path, channel: &str, root: &Path) -> SpawnRequest {
    request_from(
        exe,
        channel,
        root,
        std::env::vars_os().map(|(name, _)| name),
    )
}

fn request_from(
    exe: &Path,
    channel: &str,
    root: &Path,
    names: impl IntoIterator<Item = OsString>,
) -> SpawnRequest {
    let set_here = [ENV_CHANNEL, ENV_TEST_ROOT, ENV_TEST_IDLE_SECS];
    let mut remove_env: Vec<OsString> = lil_notes::claude::removed_vars()
        .into_iter()
        .map(OsString::from)
        .collect();
    // Windows compares the names case-insensitively.
    remove_env.extend(names.into_iter().filter(|name| {
        let upper = name.to_string_lossy().to_uppercase();
        upper.starts_with("LIL_") && !set_here.contains(&upper.as_str())
    }));
    SpawnRequest {
        exe: exe.to_path_buf(),
        args: Vec::new(),
        extra_env: vec![
            (OsString::from(ENV_CHANNEL), OsString::from(channel)),
            (OsString::from(ENV_TEST_ROOT), root.as_os_str().to_owned()),
            (
                OsString::from(ENV_TEST_IDLE_SECS),
                OsString::from(TRY_IDLE_SECS),
            ),
        ],
        remove_env,
    }
}

/// A started build: whether it still runs.
pub trait Running: Send {
    fn running(&self) -> bool;
}

impl Running for ProcessHandle {
    fn running(&self) -> bool {
        matches!(self.exit_code(), Ok(None))
    }
}

/// How a start went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tried {
    /// Started on an empty root.
    Started,
    /// Started again while the last one still runs: its root left as it is, and its own guard
    /// hands the start to its window.
    HandedOver,
}

/// What a start is: [`start`], or a test's.
pub type Start<'a> = &'a dyn Fn(&SpawnRequest) -> io::Result<Box<dyn Running>>;

/// The builds "Try this build" started, by channel.
pub struct Tries {
    started: Mutex<Vec<Started>>,
    /// A unit test's own folder, which every tried root must be in (L-12); `None` otherwise.
    under: Option<PathBuf>,
}

/// One started try: its channel, its root and its process.
type Started = (String, PathBuf, Box<dyn Running>);

/// The app's own ([`Tries`]).
pub static TRIES: Tries = Tries::new();

impl Tries {
    pub const fn new() -> Tries {
        Tries {
            started: Mutex::new(Vec::new()),
            under: None,
        }
    }

    /// A unit test's: tried roots only in `folder`.
    #[cfg(test)]
    fn under(folder: &Path) -> Tries {
        Tries {
            under: Some(folder.to_path_buf()),
            ..Tries::new()
        }
    }

    /// Whether `temp` may hold a tried root: anywhere in the app; under test (a unit test, or a
    /// test runner that called [`record_only`]) only in the test's own folder.
    fn may_use(&self, temp: &Path) -> bool {
        let folder = self
            .under
            .as_deref()
            .or_else(|| TEST_FOLDER.get().map(PathBuf::as_path));
        let under_test = cfg!(test) || TEST_FOLDER.get().is_some();
        !under_test || folder.is_some_and(|f| f.is_absolute() && temp.starts_with(f))
    }

    /// Starts the runner's app `exe` for the note `id` beside this app, on [`try_channel`] with
    /// [`try_root`] in `temp`, through `start`; why not, in words.
    pub fn try_build(
        &self,
        exe: &Path,
        id: &NoteId,
        temp: &Path,
        start: Start<'_>,
    ) -> Result<Tried, String> {
        if !exe.is_file() {
            return Err(
                "There is no runner build to try yet: the runner builds it when it checks a note."
                    .into(),
            );
        }
        // L-12: under test, nothing outside the test's own folder (the real temporary folder,
        // where the owner's tried builds are) is swept or made.
        if !self.may_use(temp) {
            return Err(
                "Under test, a tried build's root must be in the test's own temporary folder."
                    .into(),
            );
        }
        let channel = try_channel(id);
        let root = try_root(temp, id);
        let req = request(exe, &channel, &root);
        let mut started = self.lock();
        started.retain(|(_, _, run)| run.running());
        // The other roots in the temporary folder that no running try of this app uses: each
        // removed, or skipped when it can't be (its build or core still has it open).
        let in_use: Vec<&Path> = started.iter().map(|(_, r, _)| r.as_path()).collect();
        sweep_roots(temp, &root, &in_use);
        if started.iter().any(|(c, _, _)| *c == channel) {
            // Its root stays as it is; its own guard hands this start to its window.
            start(&req).map_err(not_started)?;
            return Ok(Tried::HandedOver);
        }
        empty_root(&root)?;
        let run = start(&req).map_err(not_started)?;
        tracing::info!(channel = %channel, "the runner's build starts beside this app");
        started.push((channel, root, run));
        Ok(Tried::Started)
    }

    /// [`Tries::try_build`] on a thread of its own, so the folder removal, the sweep and the
    /// start stay off the GUI thread (L-14); `done` gets how it went, on that thread. Err when
    /// the thread can't be made.
    pub fn try_later<S, D>(
        &'static self,
        exe: PathBuf,
        id: NoteId,
        temp: PathBuf,
        start: S,
        done: D,
    ) -> io::Result<()>
    where
        S: Fn(&SpawnRequest) -> io::Result<Box<dyn Running>> + Send + 'static,
        D: FnOnce(Result<Tried, String>) + Send + 'static,
    {
        std::thread::Builder::new()
            .name("lil-try-build".into())
            .spawn(move || done(self.try_build(&exe, &id, &temp, &start)))
            .map(|_| ())
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Started>> {
        self.started.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Removes every `lil-try-*` folder in `temp` but `keep` and those `in_use`; one that can't be
/// removed is skipped, silently.
fn sweep_roots(temp: &Path, keep: &Path, in_use: &[&Path]) {
    let Ok(entries) = std::fs::read_dir(temp) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let ours = entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with(ROOT_PREFIX));
        if !ours
            || !entry.file_type().is_ok_and(|t| t.is_dir())
            || path == keep
            || in_use.contains(&path.as_path())
        {
            continue;
        }
        let _ = std::fs::remove_dir_all(&path);
    }
}

/// `root` made anew, empty but for the test channel's `roaming`, `local` and `profile` folders.
fn empty_root(root: &Path) -> Result<(), String> {
    if root.exists() {
        std::fs::remove_dir_all(root).map_err(|e| {
            tracing::warn!(error = %e, "the tried build's old test root can't be removed");
            "The last tried build of this note is still closing. Try again in a few minutes."
                .to_string()
        })?;
    }
    for sub in ["roaming", "local", "profile"] {
        std::fs::create_dir_all(root.join(sub))
            .map_err(|e| format!("Can't make the tried build's test folder: {e}"))?;
    }
    Ok(())
}

fn not_started(e: io::Error) -> String {
    tracing::error!(error = %e, "the runner's build didn't start");
    format!("The runner's build didn't start: {e}")
}

impl Default for Tries {
    fn default() -> Tries {
        Tries::new()
    }
}

/// The real start: detached, with no console (`DETACHED_PROCESS`).
pub fn start_detached(req: &SpawnRequest) -> io::Result<Box<dyn Running>> {
    spawn_detached(req).map(|h| Box::new(h) as Box<dyn Running>)
}

/// Set once by a test runner ([`record_only`]): its own temporary folder. Starts are then
/// recorded, never made, and tried roots go only in that folder.
static TEST_FOLDER: OnceLock<PathBuf> = OnceLock::new();
/// The last start asked for, made or recorded.
static LAST: Mutex<Option<SpawnRequest>> = Mutex::new(None);

fn last() -> MutexGuard<'static, Option<SpawnRequest>> {
    LAST.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A test runner's: from now on this process records starts and makes none, and its tried
/// roots go in `folder`, the runner's own temporary folder, never the real one (the QML tests'
/// `main.cpp` calls it before any test).
pub fn record_only(folder: &Path) {
    let _ = TEST_FOLDER.set(folder.to_path_buf());
}

/// Whether a test runner called [`record_only`]: then nothing is started, the note runner
/// (`crate::notes_worker::start`) included.
pub fn recording() -> bool {
    TEST_FOLDER.get().is_some()
}

/// Where the app's tried roots go: the temporary folder, or a test runner's own
/// ([`record_only`]).
pub fn temp_base() -> PathBuf {
    TEST_FOLDER
        .get()
        .cloned()
        .unwrap_or_else(std::env::temp_dir)
}

/// The app's start: [`start_detached`], or, after [`record_only`], none. Either way the request
/// is kept for [`last_request`].
pub fn start(req: &SpawnRequest) -> io::Result<Box<dyn Running>> {
    *last() = Some(req.clone());
    if TEST_FOLDER.get().is_some() {
        return Ok(Box::new(Recorded));
    }
    start_detached(req)
}

/// The last start [`start`] was asked for.
pub fn last_request() -> Option<SpawnRequest> {
    last().clone()
}

/// A recorded start: never running.
struct Recorded;

impl Running for Recorded {
    fn running(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct Fake(Arc<AtomicBool>);

    impl Running for Fake {
        fn running(&self) -> bool {
            self.0.load(Ordering::SeqCst)
        }
    }

    fn env_of(req: &SpawnRequest, name: &str) -> Option<OsString> {
        req.extra_env
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
    }

    #[test] // spec: QA-096
    fn the_tried_build_starts_on_its_own_test_channel_and_empty_root() {
        let tmp = tempfile::tempdir().unwrap();
        let temp = tmp.path().join("temp");
        std::fs::create_dir_all(&temp).unwrap();
        let exe = tmp.path().join("runner").join("lil-image.exe");
        let id = NoteId::parse("dn_00000000002a").unwrap();
        let tries = Tries::under(tmp.path());
        let asked: RefCell<Vec<SpawnRequest>> = RefCell::new(Vec::new());
        let alive = Arc::new(AtomicBool::new(true));
        let start = |req: &SpawnRequest| -> io::Result<Box<dyn Running>> {
            asked.borrow_mut().push(req.clone());
            Ok(Box::new(Fake(alive.clone())))
        };

        // No build yet: nothing starts.
        let none = tries.try_build(&exe, &id, &temp, &start).unwrap_err();
        assert!(none.contains("no runner build"), "{none}");
        assert!(asked.borrow().is_empty());

        // A root left from before is emptied first.
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"").unwrap();
        let root = try_root(&temp, &id);
        assert_eq!(root, temp.join("lil-try-00000000002a"));
        std::fs::create_dir_all(root.join("roaming")).unwrap();
        std::fs::write(root.join("roaming").join("old.toml"), b"x").unwrap();
        assert_eq!(
            tries.try_build(&exe, &id, &temp, &start),
            Ok(Tried::Started)
        );
        let req = asked.borrow()[0].clone();
        assert_eq!(req.exe, exe);
        assert!(req.args.is_empty(), "nothing on the command line");
        assert_eq!(
            env_of(&req, "LIL_CHANNEL"),
            Some(OsString::from("test-try-00000000002a"))
        );
        assert_eq!(env_of(&req, "LIL_TEST_ROOT"), Some(root.clone().into()));
        // Its core leaves about 30 s after its window closes (test channels only).
        assert_eq!(
            env_of(&req, "LIL_TEST_IDLE_SECS"),
            Some(OsString::from("30"))
        );
        assert_eq!(
            req.extra_env.len(),
            3,
            "the channel, the root and the idle time only"
        );
        let files = walk(&root);
        assert!(
            files.is_empty(),
            "the root is empty at the start: {files:?}"
        );
        for sub in ["roaming", "local", "profile"] {
            assert!(root.join(sub).is_dir(), "{sub}");
        }

        // A second start while it runs: handed over, its root untouched.
        std::fs::write(root.join("local").join("state.db"), b"db").unwrap();
        assert_eq!(
            tries.try_build(&exe, &id, &temp, &start),
            Ok(Tried::HandedOver)
        );
        assert_eq!(asked.borrow().len(), 2);
        assert!(root.join("local").join("state.db").is_file());

        // Once it has ended, the next start is on an empty root again.
        alive.store(false, Ordering::SeqCst);
        assert_eq!(
            tries.try_build(&exe, &id, &temp, &start),
            Ok(Tried::Started)
        );
        assert!(walk(&root).is_empty());

        // A start that fails is said.
        let failing =
            |_: &SpawnRequest| -> io::Result<Box<dyn Running>> { Err(io::Error::other("refused")) };
        alive.store(false, Ordering::SeqCst);
        let err = tries.try_build(&exe, &id, &temp, &failing).unwrap_err();
        assert!(err.contains("didn't start"), "{err}");
    }

    /// The child's environment as lil-platform makes it (`environment_block`): `base` without
    /// `remove_env`, then `extra_env` over it, names compared case-insensitively.
    fn child_env(base: &[(&str, &str)], req: &SpawnRequest) -> Vec<(String, String)> {
        let key = |n: &str| n.to_uppercase();
        let removed: Vec<String> = req
            .remove_env
            .iter()
            .map(|n| key(&n.to_string_lossy()))
            .collect();
        let mut out: Vec<(String, String)> = base
            .iter()
            .filter(|(n, _)| !removed.contains(&key(n)))
            .map(|(n, v)| (n.to_string(), v.to_string()))
            .collect();
        for (n, v) in &req.extra_env {
            let (n, v) = (
                n.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            );
            out.retain(|(o, _)| key(o) != key(&n));
            out.push((n, v));
        }
        out
    }

    #[test] // spec: QA-096
    fn the_tried_build_gets_none_of_the_apps_own_settings_or_keys() {
        // The app's environment before the click: each kind of variable set.
        let base = [
            ("PATH", "C:\\Windows"),
            ("ANTHROPIC_API_KEY", "sk-fake"),
            ("GIT_DIR", "C:\\Users\\Fake\\repo\\.git"),
            ("gh_token", "fake"),
            ("LIL_CHANNEL", "dev"),
            ("LIL_TEST_ROOT", "C:\\Users\\Fake\\root"),
            ("LIL_TEST_IDLE_SECS", "5"),
            ("LIL_TEST_PARENT_PID", "42"),
            ("LIL_PLAN_BRANCH", "plan-x"),
            ("lil_log", "debug"),
        ];
        let id = NoteId::parse("dn_00000000002a").unwrap();
        let root = Path::new("C:\\Users\\Fake\\temp\\lil-try-00000000002a");
        let req = request_from(
            Path::new("C:\\Users\\Fake\\lil-image.exe"),
            &try_channel(&id),
            root,
            base.iter().map(|(n, _)| OsString::from(n)),
        );
        // A starter that records the environment the build would get.
        let seen: RefCell<Vec<(String, String)>> = RefCell::new(Vec::new());
        let start = |req: &SpawnRequest| -> io::Result<Box<dyn Running>> {
            *seen.borrow_mut() = child_env(&base, req);
            Ok(Box::new(Recorded))
        };
        start(&req).unwrap();
        let mut env = seen.borrow().clone();
        env.sort();
        assert_eq!(
            env,
            vec![
                ("LIL_CHANNEL".into(), "test-try-00000000002a".into()),
                ("LIL_TEST_IDLE_SECS".into(), "30".into()),
                ("LIL_TEST_ROOT".into(), root.to_string_lossy().into_owned()),
                ("PATH".into(), "C:\\Windows".into()),
            ]
        );
        // The runner's list is the one used, not a copy of it.
        for name in lil_notes::claude::removed_vars() {
            assert!(req.remove_env.iter().any(|n| n == name), "{name}");
        }
    }

    #[test] // spec: QA-096
    fn a_click_removes_the_other_tried_roots_not_in_use() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let tmp = tempfile::tempdir().unwrap();
        let temp = tmp.path().join("temp");
        let exe = tmp.path().join("lil-image.exe");
        std::fs::create_dir_all(&temp).unwrap();
        std::fs::write(&exe, b"").unwrap();
        let tries = Tries::under(tmp.path());
        let alive = Arc::new(AtomicBool::new(true));
        let start = |_: &SpawnRequest| -> io::Result<Box<dyn Running>> {
            Ok(Box::new(Fake(alive.clone())))
        };
        let running = NoteId::parse("dn_000000000001").unwrap();
        tries.try_build(&exe, &running, &temp, &start).unwrap();
        let in_use = try_root(&temp, &running);
        std::fs::write(in_use.join("local").join("state.db"), b"db").unwrap();

        // Left from before: one free, one held open (can't be removed), and others' folders.
        let free = temp.join("lil-try-000000000002");
        std::fs::create_dir_all(free.join("local")).unwrap();
        std::fs::write(free.join("local").join("state.db"), b"db").unwrap();
        let held = temp.join("lil-try-000000000003");
        std::fs::create_dir_all(&held).unwrap();
        let _open = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .share_mode(0)
            .open(held.join("state.db"))
            .unwrap();
        let other = temp.join("lil-testenv-x");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(temp.join("lil-try-file"), b"x").unwrap();

        let id = NoteId::parse("dn_000000000004").unwrap();
        assert_eq!(
            tries.try_build(&exe, &id, &temp, &start),
            Ok(Tried::Started)
        );
        assert!(!free.exists(), "a root not in use is removed");
        assert!(
            held.join("state.db").is_file(),
            "a root that can't go is skipped"
        );
        assert!(
            in_use.join("local").join("state.db").is_file(),
            "a running build's root stays"
        );
        assert!(other.is_dir() && temp.join("lil-try-file").is_file());
        assert!(try_root(&temp, &id).is_dir());
    }

    #[test] // spec: QA-096
    fn under_test_a_root_outside_the_tests_own_folder_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let mine = tmp.path().join("mine");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&mine).unwrap();
        std::fs::create_dir_all(outside.join("lil-try-000000000002")).unwrap();
        let exe = tmp.path().join("lil-image.exe");
        std::fs::write(&exe, b"").unwrap();
        let id = NoteId::parse("dn_000000000004").unwrap();
        let start = |_: &SpawnRequest| -> io::Result<Box<dyn Running>> { Ok(Box::new(Recorded)) };

        // Another folder than the test's own (the real temporary folder, say): refused, nothing
        // swept, made or started.
        let tries = Tries::under(&mine);
        let err = tries.try_build(&exe, &id, &outside, &start).unwrap_err();
        assert!(err.contains("test"), "{err}");
        assert!(outside.join("lil-try-000000000002").is_dir());
        assert!(!try_root(&outside, &id).exists());
        // A Tries no test folder was given refuses every folder under test.
        let err = Tries::new()
            .try_build(&exe, &id, &mine, &start)
            .unwrap_err();
        assert!(err.contains("test"), "{err}");
        assert!(!try_root(&mine, &id).exists());
        // In the test's own folder it goes.
        assert_eq!(
            tries.try_build(&exe, &id, &mine, &start),
            Ok(Tried::Started)
        );
    }

    #[test] // spec: QA-096
    fn the_roots_and_the_start_are_made_off_the_calling_thread() {
        use std::sync::mpsc;
        let tmp = tempfile::tempdir().unwrap();
        let temp = tmp.path().join("temp");
        std::fs::create_dir_all(temp.join("lil-try-000000000002")).unwrap();
        let exe = tmp.path().join("lil-image.exe");
        std::fs::write(&exe, b"").unwrap();
        let id = NoteId::parse("dn_000000000004").unwrap();
        let tries: &'static Tries = Box::leak(Box::new(Tries::under(tmp.path())));
        let caller = std::thread::current().id();

        // The start, after the sweep and the root, on the other thread.
        let (seen, saw) = mpsc::channel();
        let (done, went) = mpsc::channel();
        let swept = temp.join("lil-try-000000000002");
        let root = try_root(&temp, &id);
        tries
            .try_later(
                exe.clone(),
                id.clone(),
                temp.clone(),
                move |_: &SpawnRequest| -> io::Result<Box<dyn Running>> {
                    seen.send((std::thread::current().id(), swept.exists(), root.is_dir()))
                        .unwrap();
                    Ok(Box::new(Recorded))
                },
                move |tried| done.send((std::thread::current().id(), tried)).unwrap(),
            )
            .unwrap();
        let wait = std::time::Duration::from_secs(10);
        let (on, swept_still, rooted) = saw.recv_timeout(wait).unwrap();
        assert_ne!(on, caller, "the start is off the calling thread");
        assert!(
            !swept_still && rooted,
            "the start waits for the sweep and the root"
        );
        let (on, tried) = went.recv_timeout(wait).unwrap();
        assert_ne!(on, caller);
        assert_eq!(tried, Ok(Tried::Started));

        // A failure comes back in words.
        let (done, went) = mpsc::channel();
        tries
            .try_later(
                exe,
                id,
                temp,
                |_: &SpawnRequest| -> io::Result<Box<dyn Running>> {
                    Err(io::Error::other("refused"))
                },
                move |tried| done.send(tried).unwrap(),
            )
            .unwrap();
        let err = went.recv_timeout(wait).unwrap().unwrap_err();
        assert!(err.contains("didn't start"), "{err}");
    }

    #[test] // spec: QA-096
    fn the_tried_build_never_runs_on_the_apps_own_channel() {
        for id in ["dn_000000000001", "dn_abcdef012345"] {
            let id = NoteId::parse(id).unwrap();
            let channel = try_channel(&id);
            assert!(channel.starts_with("test-try-"), "{channel}");
            assert!(!channel.contains("dn_"));
            let parsed: lil_platform::Channel = channel.parse().unwrap();
            assert!(
                matches!(parsed, lil_platform::Channel::Test(_)),
                "{channel}"
            );
            assert!(parsed.is_valid());
        }
    }

    /// The files under `root` (folders aside).
    fn walk(root: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(root).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                out.extend(walk(&path));
            } else {
                out.push(path);
            }
        }
        out
    }
}
