//! The app's own state (P4a-R16): `<local dir>\apps\<app>\state.json`,
//! `{"state": 1, "workspaces": {"<workspace id>": {"last_seen_at": "<RFC 3339>"}}}`, kept per
//! app and per machine, never in the core.
//!
//! A file that doesn't parse is set aside as `state.json.bad-<YYYYMMDDTHHMMSSZ>` and the app
//! starts with no state; writes go through `replace_file` (P4a-R16), but for the first start's
//! record, which is made only if there is no file and never replaces one.

use std::collections::BTreeMap;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use lil_platform::Env;
use serde::{Deserialize, Serialize};

use lil_protocol::codes::APP_STATE_UNUSABLE;

use crate::diagnostics::{self, At};
use crate::format::parse_utc_ms;
use crate::layout_file::{retry_shared, set_aside, write_replacing};

/// The `state` version this build reads and writes.
pub const STATE_VERSION: u64 = 1;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Seen {
    last_seen_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StateFile {
    state: u64,
    workspaces: BTreeMap<String, Seen>,
}

/// One app's state, read from and written to its `state.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppState {
    path: PathBuf,
    workspaces: BTreeMap<String, Seen>,
    /// The file is there and couldn't be read: writing now would drop what it holds.
    unread: bool,
    /// The file was there and didn't parse (or had another version), and was set aside by this load:
    /// what it held is gone, but a write now drops nothing more.
    set_aside: bool,
}

impl AppState {
    /// `env`'s state of `app` (`Env::app_state_dir`). A missing file is no state; one that
    /// doesn't parse is set aside first.
    pub fn load(env: &Env, app: &str) -> AppState {
        AppState::load_from(&env.app_state_dir(app).join("state.json"))
    }

    /// The state in the app's state folder `dir` (what QML is handed, `ShellState`'s `dir`).
    pub fn load_in(dir: &Path) -> AppState {
        AppState::load_from(&dir.join("state.json"))
    }

    /// A file that can't be read, or doesn't parse and can't be set aside, is reported
    /// (`app.state_unusable`, Appendix M "App reports"); a read that finds the file well, or no
    /// file, passes.
    fn load_from(path: &Path) -> AppState {
        let at = At::file("app_state.load", path);
        let mut unread = false;
        let mut set_aside_now = false;
        // A program holding the file for a moment is waited for (SHARE_WAIT), so a brief hold doesn't
        // make it unread, which refuses Home's write.
        // Text that isn't UTF-8 is a file that doesn't parse, as LayoutFile::load takes it.
        let read = match retry_shared(|| std::fs::read_to_string(path)) {
            Err(e) if e.kind() == io::ErrorKind::InvalidData => Ok(String::new()),
            other => other,
        };
        let workspaces = match read {
            Ok(text) => match serde_json::from_str::<StateFile>(&text) {
                Ok(file) if file.state == STATE_VERSION => {
                    diagnostics::passed(&APP_STATE_UNUSABLE, &at);
                    file.workspaces
                }
                Ok(_) | Err(_) => {
                    set_aside_now = true;
                    if let Err(e) = set_aside(path, &utc_now()) {
                        tracing::warn!(error = %e, "the app state couldn't be set aside");
                        diagnostics::report(
                            &APP_STATE_UNUSABLE,
                            &at,
                            "The app's state doesn't parse and couldn't be set aside.",
                            diagnostics::io_data(&e),
                        );
                    }
                    BTreeMap::new()
                }
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                diagnostics::passed(&APP_STATE_UNUSABLE, &at);
                BTreeMap::new()
            }
            Err(e) => {
                tracing::warn!(error = %e, "the app state can't be read");
                diagnostics::report(
                    &APP_STATE_UNUSABLE,
                    &at,
                    "The app's state can't be read.",
                    diagnostics::io_data(&e),
                );
                unread = true;
                BTreeMap::new()
            }
        };
        AppState {
            path: path.to_path_buf(),
            workspaces,
            unread,
            set_aside: set_aside_now,
        }
    }

    /// The file is there and couldn't be read, so [`AppState::last_seen`] says nothing of what it
    /// holds: a workspace with no time here may have had one.
    pub fn unread(&self) -> bool {
        self.unread
    }

    /// This load set a file that didn't parse aside (`state.json.bad-*`): the start isn't the
    /// app's first (Appendix G, app state), though the times it held are gone. Writes go on.
    pub fn was_set_aside(&self) -> bool {
        self.set_aside
    }

    /// When workspace `ws` was last seen in this app (RFC 3339), if ever.
    pub fn last_seen(&self, ws: &str) -> Option<String> {
        self.workspaces.get(ws).map(|s| s.last_seen_at.clone())
    }

    /// Records `at` (RFC 3339) as when `ws` was last seen, and writes the file.
    ///
    /// # Errors
    /// Why it wasn't written, among them that the file couldn't be read when this was loaded: the
    /// write would replace the other workspaces' times with nothing.
    pub fn set_last_seen(&mut self, ws: &str, at: &str) -> io::Result<()> {
        if self.unread {
            return Err(io::Error::other(
                "the app state couldn't be read, so it isn't written over",
            ));
        }
        self.workspaces.insert(
            ws.to_string(),
            Seen {
                last_seen_at: at.to_string(),
            },
        );
        let file = StateFile {
            state: STATE_VERSION,
            workspaces: self.workspaces.clone(),
        };
        let text = serde_json::to_vec_pretty(&file).map_err(io::Error::other)?;
        write_replacing(&self.path, &text)
    }
}

/// Home's kept time for `ws` in the state folder `dir`, read from one load: the time (RFC 3339, empty
/// when none or when it doesn't read), and whether the file's time was lost, so that an empty one is
/// no first run: the file couldn't be read, or didn't parse and was set aside. One load, so a hold
/// that ends between two reads can't turn a lost time into a first run.
pub fn kept_time(dir: &Path, ws: &str) -> (String, bool) {
    let state = AppState::load_in(dir);
    let at = state
        .last_seen(ws)
        .filter(|at| parse_utc_ms(at).is_some())
        .unwrap_or_default();
    let lost = at.is_empty() && (state.unread() || state.was_set_aside());
    (at, lost)
}

/// Whether this start is the app's first on its channel, `dir` being its state folder
/// (`Env::app_state_dir`): it only reads. A `state.json` that was set aside, or a folder that can't be
/// read, isn't a first start (Appendix G, app state).
pub fn is_first_start(dir: &Path) -> bool {
    match std::fs::read_dir(dir) {
        Ok(entries) => !entries.flatten().any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .to_ascii_lowercase()
                .starts_with("state.json")
        }),
        Err(e) => e.kind() == io::ErrorKind::NotFound,
    }
}

/// The record that the first start's offer has been made or wasn't needed: `state.json` with no
/// workspaces, unless there is one by now. It never replaces a file: the app's other writer (Home's
/// last seen time) may have got there first.
pub fn record_first_start(dir: &Path) -> io::Result<()> {
    let file = StateFile {
        state: STATE_VERSION,
        workspaces: BTreeMap::new(),
    };
    let text = serde_json::to_vec_pretty(&file).map_err(io::Error::other)?;
    std::fs::create_dir_all(dir)?;
    let created = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join("state.json"));
    match created {
        Ok(mut new) => new.write_all(&text),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e),
    }
}

/// Now, as `YYYYMMDDTHHMMSSZ`.
pub(crate) fn utc_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default();
    lil_schema::time::compact(secs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    use crate::layout_file::AFTER_SLEEP;
    use lil_platform::{Channel, Roots};

    fn env(root: &Path) -> Env {
        let roots = Roots {
            roaming: root.join("roaming"),
            local: root.join("local"),
            user_profile: root.join("profile"),
        };
        Env::with_roots(
            "test-appstate".parse::<Channel>().unwrap(),
            roots,
            "S-1-5-21-1-2-3-1001".to_string(),
        )
    }

    #[test] // spec: APP-111
    fn app_state_round_trips_last_seen_per_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let env = env(dir.path());
        let mut state = AppState::load(&env, "image");
        assert_eq!(state.last_seen("ws_a"), None);
        state.set_last_seen("ws_a", "2026-10-27T10:00:00Z").unwrap();
        state.set_last_seen("ws_b", "2026-10-26T09:00:00Z").unwrap();
        state.set_last_seen("ws_a", "2026-10-27T11:30:00Z").unwrap();

        let path = env.app_state_dir("image").join("state.json");
        let text: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            text,
            serde_json::json!({"state": 1, "workspaces": {
                "ws_a": {"last_seen_at": "2026-10-27T11:30:00Z"},
                "ws_b": {"last_seen_at": "2026-10-26T09:00:00Z"}}})
        );

        let again = AppState::load(&env, "image");
        assert_eq!(
            again.last_seen("ws_a").as_deref(),
            Some("2026-10-27T11:30:00Z")
        );
        assert_eq!(
            again.last_seen("ws_b").as_deref(),
            Some("2026-10-26T09:00:00Z")
        );
        assert_eq!(again, state);
        // Each app keeps its own.
        assert_eq!(AppState::load(&env, "other").last_seen("ws_a"), None);
    }

    #[test] // spec: P4a-R16
    fn a_read_error_never_writes_over_the_other_workspaces() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let env = env(dir.path());
        let mut state = AppState::load(&env, "image");
        state.set_last_seen("ws_a", "2026-10-27T10:00:00Z").unwrap();
        state.set_last_seen("ws_b", "2026-10-26T09:00:00Z").unwrap();
        let path = env.app_state_dir("image").join("state.json");
        // Another program holds the file for a moment: no sharing, so a read fails.
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        let mut unread = AppState::load(&env, "image");
        drop(held);
        assert_eq!(unread.last_seen("ws_b"), None);
        // The write is refused, not made with only this workspace in it.
        assert!(
            unread
                .set_last_seen("ws_a", "2026-10-28T10:00:00Z")
                .is_err()
        );
        let again = AppState::load(&env, "image");
        assert_eq!(
            again.last_seen("ws_a").as_deref(),
            Some("2026-10-27T10:00:00Z")
        );
        assert_eq!(
            again.last_seen("ws_b").as_deref(),
            Some("2026-10-26T09:00:00Z")
        );
    }

    /// Holds `path` open from another thread, with `share` (FILE_SHARE_* bits), for `ms`, as a person's
    /// tool, a backup program or an antivirus can; returns once it is held.
    fn hold(path: &Path, share: u32, ms: u64) -> std::thread::JoinHandle<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let (held, path) = (std::sync::mpsc::channel(), path.to_path_buf());
        let worker = std::thread::spawn(move || {
            let file = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(share)
                .open(&path)
                .unwrap();
            held.0.send(()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(ms));
            drop(file);
        });
        held.1.recv().unwrap();
        worker
    }

    /// A reader that doesn't share deletion (PowerShell's Get-Content) holds the file for a moment:
    /// the write waits for it rather than failing (P4a-R16).
    #[test] // spec: P4a-R16
    fn a_brief_hold_doesnt_fail_a_write() {
        let dir = tempfile::tempdir().unwrap();
        let env = env(dir.path());
        let mut state = AppState::load(&env, "image");
        state.set_last_seen("ws_a", "2026-10-27T10:00:00Z").unwrap();
        let path = env.app_state_dir("image").join("state.json");
        // FILE_SHARE_READ | FILE_SHARE_WRITE, no FILE_SHARE_DELETE.
        let holder = hold(&path, 0x1 | 0x2, 5);
        let mut again = AppState::load(&env, "image");
        again.set_last_seen("ws_a", "2026-10-28T10:00:00Z").unwrap();
        holder.join().unwrap();
        assert_eq!(
            AppState::load(&env, "image").last_seen("ws_a").as_deref(),
            Some("2026-10-28T10:00:00Z")
        );
    }

    /// Runs `op` while another handle holds `path`, sharing what `share` says, and lets go of it once
    /// the retries have slept for 2 s in all. Returns what `op` did, whether the file was still held
    /// when it returned, and how long the retries slept.
    fn while_held<T>(path: &Path, share: u32, op: impl FnOnce() -> T) -> (T, bool, Duration) {
        use std::os::windows::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(share)
            .open(path)
            .unwrap();
        let holder = Rc::new(RefCell::new((Some(file), Duration::ZERO)));
        let told = holder.clone();
        AFTER_SLEEP.set(Box::new(move |pause| {
            let (file, slept) = &mut *told.borrow_mut();
            *slept += pause;
            if *slept >= Duration::from_secs(2) {
                *file = None;
            }
        }));
        let done = op();
        AFTER_SLEEP.set(Box::new(|_| ()));
        let (file, slept) = &*holder.borrow();
        (done, file.is_some(), *slept)
    }

    /// A hold that lasts isn't waited out: the read and the write each give up while the other
    /// program still holds the file, having slept for 50 ms at most, since they run on the GUI
    /// thread, and Home's next mark tries again.
    #[test] // spec: P4a-R16
    fn a_lasting_hold_fails_without_holding_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let env = env(dir.path());
        let mut state = AppState::load(&env, "image");
        state.set_last_seen("ws_a", "2026-10-27T10:00:00Z").unwrap();
        let path = env.app_state_dir("image").join("state.json");
        let mut again = AppState::load(&env, "image");
        // Not `SHARE_WAIT`: a longer one must fail here.
        let longest = Duration::from_millis(50);
        // FILE_SHARE_READ | FILE_SHARE_WRITE, no FILE_SHARE_DELETE.
        let (write, held, slept) = while_held(&path, 0x1 | 0x2, || {
            again.set_last_seen("ws_a", "2026-10-28T10:00:00Z")
        });
        assert!(held, "the write waited the hold out: {write:?}");
        assert!(write.is_err());
        assert!(slept <= longest, "the write slept {slept:?}");
        let (mut unread, held, slept) = while_held(&path, 0, || AppState::load(&env, "image"));
        assert!(held, "the read waited the hold out");
        assert!(slept <= longest, "the read slept {slept:?}");
        assert!(
            unread
                .set_last_seen("ws_a", "2026-10-28T10:00:00Z")
                .is_err(),
            "unread"
        );
    }

    /// A state.json that isn't UTF-8 is set aside like one that doesn't parse, so Home's writes go on.
    #[test] // spec: P4a-R16
    fn a_state_that_isnt_utf8_is_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        let env = env(dir.path());
        let app_dir = env.app_state_dir("image");
        std::fs::create_dir_all(&app_dir).unwrap();
        std::fs::write(app_dir.join("state.json"), [b'{', 0xFF, b'}']).unwrap();
        let mut state = AppState::load(&env, "image");
        let names: Vec<String> = std::fs::read_dir(&app_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.len() == 1 && names[0].starts_with("state.json.bad-"),
            "{names:?}"
        );
        state.set_last_seen("ws_a", "2026-10-28T10:00:00Z").unwrap();
        assert_eq!(
            AppState::load(&env, "image").last_seen("ws_a").as_deref(),
            Some("2026-10-28T10:00:00Z")
        );
    }

    /// One that shares nothing, for a moment: the read waits for it, so the state isn't taken for
    /// unreadable and Home's time isn't refused.
    #[test] // spec: P4a-R16
    fn a_brief_exclusive_hold_doesnt_fail_a_read() {
        let dir = tempfile::tempdir().unwrap();
        let env = env(dir.path());
        let mut state = AppState::load(&env, "image");
        state.set_last_seen("ws_a", "2026-10-27T10:00:00Z").unwrap();
        let path = env.app_state_dir("image").join("state.json");
        let holder = hold(&path, 0, 5);
        let mut read = AppState::load(&env, "image");
        holder.join().unwrap();
        assert_eq!(
            read.last_seen("ws_a").as_deref(),
            Some("2026-10-27T10:00:00Z")
        );
        read.set_last_seen("ws_b", "2026-10-28T10:00:00Z").unwrap();
    }

    /// A `state.json` that can't be read is told apart from one that isn't there, so Home needn't take
    /// it for a first run: a folder of that name (PermissionDenied, not NotFound), and a file another
    /// program holds for longer than the read waits.
    #[test] // spec: P4a-R16
    fn a_state_that_cannot_be_read_is_not_a_missing_one() {
        let dir = tempfile::tempdir().unwrap();
        let env = env(dir.path());
        let app_dir = env.app_state_dir("image");
        assert!(
            !AppState::load(&env, "image").unread(),
            "no file is no state, and not an unreadable one"
        );
        std::fs::create_dir_all(app_dir.join("state.json")).unwrap();
        let state = AppState::load_in(&app_dir);
        assert!(state.unread());
        assert_eq!(state.last_seen("ws_a"), None);

        // A file held with no sharing for longer than the read waits.
        let held_dir = env.app_state_dir("held");
        std::fs::create_dir_all(&held_dir).unwrap();
        AppState::load_in(&held_dir)
            .set_last_seen("ws_a", "2026-10-27T10:00:00Z")
            .unwrap();
        let holder = hold(&held_dir.join("state.json"), 0, 500);
        let held = AppState::load_in(&held_dir);
        holder.join().unwrap();
        assert!(held.unread(), "a held file is unread");
        assert_eq!(held.last_seen("ws_a"), None);
        assert_eq!(
            AppState::load_in(&held_dir).last_seen("ws_a").as_deref(),
            Some("2026-10-27T10:00:00Z"),
            "and read once the hold ends"
        );

        // A file that parses is read; one that doesn't is set aside, which isn't unread.
        let other = env.app_state_dir("other");
        std::fs::create_dir_all(&other).unwrap();
        record_first_start(&other).unwrap();
        assert!(!AppState::load_in(&other).unread());
        std::fs::write(other.join("state.json"), "{nope").unwrap();
        assert!(!AppState::load_in(&other).unread());
    }

    /// A state that didn't parse is set aside, and says so once: the start isn't a first start, as
    /// `is_first_start` reads it (a later load finds no file).
    #[test] // spec: P4a-R16
    fn a_state_set_aside_says_so_and_still_writes() {
        let dir = tempfile::tempdir().unwrap();
        let env = env(dir.path());
        let app_dir = env.app_state_dir("image");
        assert!(!AppState::load_in(&app_dir).was_set_aside(), "no file");
        std::fs::create_dir_all(&app_dir).unwrap();
        record_first_start(&app_dir).unwrap();
        assert!(!AppState::load_in(&app_dir).was_set_aside(), "a good file");
        // Not parsing, another version, and not UTF-8.
        for (n, bytes) in [
            (1, b"{nope".to_vec()),
            (2, br#"{"state": 99, "workspaces": {}}"#.to_vec()),
            (3, vec![b'{', 0xFF, b'}']),
        ] {
            std::fs::write(app_dir.join("state.json"), bytes).unwrap();
            let mut state = AppState::load_in(&app_dir);
            assert!(state.was_set_aside(), "case {n}");
            assert!(!state.unread(), "case {n}: writes aren't refused");
            state.set_last_seen("ws_a", "2026-10-28T10:00:00Z").unwrap();
            assert!(
                !AppState::load_in(&app_dir).was_set_aside(),
                "case {n}: once"
            );
        }
    }

    /// What Home asks, from one load: the time, and whether a missing one was lost.
    #[test] // spec: P4a-R16
    fn the_kept_time_says_whether_an_empty_one_was_lost() {
        let dir = tempfile::tempdir().unwrap();
        let env = env(dir.path());
        let app_dir = env.app_state_dir("image");
        // Nothing yet: a first run.
        assert_eq!(kept_time(&app_dir, "ws_a"), (String::new(), false));
        let mut state = AppState::load_in(&app_dir);
        state.set_last_seen("ws_a", "2026-10-27T10:00:00Z").unwrap();
        assert_eq!(
            kept_time(&app_dir, "ws_a"),
            ("2026-10-27T10:00:00Z".to_string(), false)
        );
        // Another workspace of a file that reads: a first run for it.
        assert_eq!(kept_time(&app_dir, "ws_b"), (String::new(), false));
        // A time that doesn't read is none, and not lost.
        state.set_last_seen("ws_c", "yesterday").unwrap();
        assert_eq!(kept_time(&app_dir, "ws_c"), (String::new(), false));
        // Held: lost, from the one load.
        let holder = hold(&app_dir.join("state.json"), 0, 500);
        assert_eq!(kept_time(&app_dir, "ws_a"), (String::new(), true));
        holder.join().unwrap();
        // A folder of that name, and a file that doesn't parse (once).
        let bad = env.app_state_dir("bad");
        std::fs::create_dir_all(bad.join("state.json")).unwrap();
        assert_eq!(kept_time(&bad, "ws_a"), (String::new(), true));
        let torn = env.app_state_dir("torn");
        std::fs::create_dir_all(&torn).unwrap();
        std::fs::write(torn.join("state.json"), "{nope").unwrap();
        assert_eq!(kept_time(&torn, "ws_a"), (String::new(), true));
    }

    #[test] // spec: APP-022
    fn only_a_start_with_no_state_is_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let env = env(dir.path());
        let app_dir = env.app_state_dir("image");
        assert!(is_first_start(&app_dir), "no folder yet");
        assert!(!app_dir.exists(), "asking writes nothing");
        record_first_start(&app_dir).unwrap();
        assert!(!is_first_start(&app_dir), "recorded");
        // The record is a state like any other, and takes what comes later.
        let mut state = AppState::load(&env, "image");
        assert_eq!(state.last_seen("ws_a"), None);
        assert_eq!(
            std::fs::read_dir(&app_dir).unwrap().count(),
            1,
            "nothing was set aside"
        );
        state.set_last_seen("ws_a", "2026-10-27T10:00:00Z").unwrap();
        record_first_start(&app_dir).unwrap();
        assert_eq!(
            AppState::load(&env, "image").last_seen("ws_a").as_deref(),
            Some("2026-10-27T10:00:00Z"),
            "a record never writes over a state"
        );

        // A state set aside is an app that has run before.
        let other = env.app_state_dir("other");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("state.json"), "{nope").unwrap();
        let _ = AppState::load(&env, "other");
        assert!(!other.join("state.json").exists());
        assert!(!is_first_start(&other), "set aside, not new");

        // Another file in the folder (the layout) says nothing of it.
        let third = env.app_state_dir("third");
        std::fs::create_dir_all(&third).unwrap();
        std::fs::write(third.join("layout.json"), "{}").unwrap();
        assert!(is_first_start(&third));
    }

    #[test] // spec: APP-111
    fn a_bad_app_state_is_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        let env = env(dir.path());
        let app_dir = env.app_state_dir("image");
        std::fs::create_dir_all(&app_dir).unwrap();
        std::fs::write(app_dir.join("state.json"), "{nope").unwrap();
        let state = AppState::load(&env, "image");
        assert_eq!(state.last_seen("ws_a"), None);
        let names: Vec<String> = std::fs::read_dir(&app_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");
        assert!(names[0].starts_with("state.json.bad-"), "{names:?}");
    }

    /// Appendix M "App reports" (QA-106): a state file that is there and can't be read is
    /// reported once, `app.state_unusable` at `file:state.json` in the load's operation, and the
    /// app goes on without it; a load that finds no file passes.
    #[test] // spec: QA-106, QA-118
    fn a_state_file_that_cant_be_read_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        // A folder where the file goes: there, and not readable as a file.
        std::fs::create_dir(dir.path().join("state.json")).unwrap();
        let (state, seen) =
            crate::diagnostics::test_route::capture(|| AppState::load_in(dir.path()));
        assert!(state.unread());
        assert_eq!(seen.len(), 1, "{seen:?}");
        let report = &seen[0];
        crate::diagnostics::test_route::assert_is_report_of(report, "app_state_unreadable");
        assert!(report["data"]["error_kind"].is_string(), "{report}");

        std::fs::remove_dir(dir.path().join("state.json")).unwrap();
        let (_, seen) = crate::diagnostics::test_route::capture(|| AppState::load_in(dir.path()));
        let (_, pass) = crate::diagnostics::test_route::app_report("app_state_unreadable");
        assert_eq!(seen, [pass]);
    }
}
