//! The note runner's start (QA-095, P4e-R9), Qt-free: the app starts the worker as
//! `lil.exe dev notes work --exit-when-idle 60` from its own folder, detached, with no console,
//! when it sends a small note and when it starts with a small note waiting. The bridge
//! (`NotesBridge.send`, `reply`, `resendMasked` and `startWorker`) serves it to QML.
//!
//! The start inherits the app's whole environment, so a test-channel app starts a test-channel
//! worker (`LIL_CHANNEL`, `LIL_TEST_ROOT`). Nothing here keeps one worker per channel: the
//! worker's own lock does (`lil_notes::runner`), and a second worker stops at once with
//! `notes.busy`. A `lil.exe` missing beside the app, or a start that fails, leaves the note
//! `queued`; the words the Point and note panel shows then say so and what to do, never an
//! error code (the error itself goes to the log).
//!
//! The start is a parameter, so a test checks what would start without starting anything;
//! [`start`] is the real one, which only records after a test runner's
//! `crate::notes_try::record_only`.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use lil_notes::{NoteId, Size, State, Store};
use lil_platform::process::{SpawnRequest, spawn_detached};

/// The worker's program, beside the app (`deploy.cmake` ships it).
pub const LIL_EXE: &str = "lil.exe";

/// The worker's arguments (P4e-R9).
pub const ARGS: [&str; 5] = ["dev", "notes", "work", "--exit-when-idle", "60"];

/// The panel's words when `lil.exe` isn't beside the app.
pub const MISSING: &str = "Small notes stay queued: the note runner (lil.exe) isn't beside \
                           this app, so it can't start. Build or install the app again, or run \
                           `lil dev notes work` in a terminal.";

/// The panel's words when the start failed.
pub const NOT_STARTED: &str = "Small notes stay queued: the note runner (lil.exe) didn't start. \
                               Send a note again to retry, or run `lil dev notes work` in a \
                               terminal.";

/// What starts the worker: [`start`], or a test's.
pub type Start<'a> = &'a dyn Fn(&SpawnRequest) -> io::Result<()>;

/// The worker's start from the app's folder `app_dir`: `lil.exe` there with [`ARGS`], and the
/// app's environment as it is.
pub fn request(app_dir: &Path) -> SpawnRequest {
    SpawnRequest {
        exe: app_dir.join(LIL_EXE),
        args: ARGS.iter().map(OsString::from).collect(),
        extra_env: Vec::new(),
        remove_env: Vec::new(),
    }
}

/// Starts the worker from `app_dir` through `start`; why not, in the panel's words.
pub fn start_worker(app_dir: &Path, start: Start<'_>) -> Result<(), String> {
    let req = request(app_dir);
    if !req.exe.is_file() {
        tracing::warn!(exe = %req.exe.display(), "the note runner isn't beside the app");
        return Err(MISSING.into());
    }
    start(&req).map_err(|e| {
        tracing::error!(error = %e, "the note runner didn't start");
        NOT_STARTED.to_string()
    })?;
    tracing::info!("the note runner starts");
    Ok(())
}

/// After an owner's move on the note `id` (send, reply, resend): starts the worker when the
/// note is now a queued small note. `None` when there was nothing to start.
pub fn after_move(
    store: &Store,
    id: &NoteId,
    app_dir: &Path,
    start: Start<'_>,
) -> Option<Result<(), String>> {
    let (_, record) = store.get(id).ok()?;
    (record.size == Size::Small && record.state == State::Queued)
        .then(|| start_worker(app_dir, start))
}

/// At the app's start: starts the worker when a small note waits for it, `queued` or
/// `waiting_quota`. `None` when there was nothing to start.
pub fn at_start(store: &Store, app_dir: &Path, start: Start<'_>) -> Option<Result<(), String>> {
    let waits = store
        .list()
        .iter()
        .any(|n| n.size == Size::Small && matches!(n.state, State::Queued | State::WaitingQuota));
    waits.then(|| start_worker(app_dir, start))
}

/// The app's folder: this program's.
pub fn app_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
}

/// The real start: detached, with no console (`DETACHED_PROCESS`); after a test runner's
/// `crate::notes_try::record_only`, none.
pub fn start(req: &SpawnRequest) -> io::Result<()> {
    if crate::notes_try::recording() {
        return Ok(());
    }
    // The handle is closed; the worker runs on.
    spawn_detached(req).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    use lil_notes::{BuildStamp, Kind, Note, Recent};
    use serde_json::json;

    /// A draft of `size` in `store`.
    fn draft(store: &Store, size: Size) -> NoteId {
        let note = Note {
            schema: 1,
            id: NoteId::new(),
            created_utc: "2026-12-15T10:00:00Z".into(),
            sent_utc: None,
            app: "lil-image".into(),
            kind: Kind::Change,
            size,
            size_reason: "One pointed part on a change.".into(),
            text: "Make the label bold.".into(),
            picks: Vec::new(),
            windows: Vec::new(),
            context: json!({}),
            recent: Recent {
                events: Vec::new(),
                diagnostics: Vec::new(),
                log: None,
            },
            build: BuildStamp {
                commit: Some("25b76c09".into()),
                dirty: false,
                channel: "test-notes".into(),
                plan_branch: Some("plan-4e".into()),
            },
            capture_failed: false,
        };
        store.save_draft(&note).unwrap();
        note.id
    }

    /// A temporary store, and an app folder with a `lil.exe` in it.
    fn setup() -> (tempfile::TempDir, Store, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(tmp.path().join("dev-notes"));
        let app = tmp.path().join("app");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(app.join("lil.exe"), b"").unwrap();
        (tmp, store, app)
    }

    #[test] // spec: QA-095
    fn sending_a_small_note_starts_the_worker_once_from_the_apps_folder() {
        let (_tmp, store, app) = setup();
        let asked: RefCell<Vec<SpawnRequest>> = RefCell::new(Vec::new());
        let start = |req: &SpawnRequest| -> io::Result<()> {
            asked.borrow_mut().push(req.clone());
            Ok(())
        };
        let id = draft(&store, Size::Small);
        store.send(&id).unwrap();
        assert_eq!(after_move(&store, &id, &app, &start), Some(Ok(())));

        let asked = asked.borrow();
        assert_eq!(asked.len(), 1, "started once: {asked:?}");
        let req = &asked[0];
        assert_eq!(req.exe, app.join("lil.exe"));
        // lil-platform starts a program in its own folder: the app's.
        assert_eq!(req.exe.parent(), Some(app.as_path()));
        let args: Vec<&str> = req.args.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(
            args,
            ["dev", "notes", "work", "--exit-when-idle", "60"],
            "P4e-R9's arguments, exactly"
        );
        // The app's environment as it is: a test-channel app starts a test-channel worker.
        assert!(
            req.extra_env.is_empty() && req.remove_env.is_empty(),
            "{req:?}"
        );
        // The note stays queued for the worker.
        assert_eq!(store.get(&id).unwrap().1.state, State::Queued);
    }

    #[test] // spec: QA-095
    fn a_big_note_starts_no_worker() {
        let (_tmp, store, app) = setup();
        let asked = RefCell::new(0);
        let start = |_: &SpawnRequest| -> io::Result<()> {
            *asked.borrow_mut() += 1;
            Ok(())
        };
        let id = draft(&store, Size::Big);
        store.send(&id).unwrap();
        assert_eq!(after_move(&store, &id, &app, &start), None);
        // A draft starts none either.
        let draft_id = draft(&store, Size::Small);
        assert_eq!(after_move(&store, &draft_id, &app, &start), None);
        assert_eq!(*asked.borrow(), 0);
    }

    #[test] // spec: QA-095
    fn a_missing_lil_exe_leaves_the_note_queued_and_says_what_to_do() {
        let (tmp, store, _app) = setup();
        let empty = tmp.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        let asked = RefCell::new(0);
        let start = |_: &SpawnRequest| -> io::Result<()> {
            *asked.borrow_mut() += 1;
            Ok(())
        };
        let id = draft(&store, Size::Small);
        store.send(&id).unwrap();
        let words = after_move(&store, &id, &empty, &start)
            .unwrap()
            .unwrap_err();
        assert_eq!(words, MISSING);
        assert!(
            words.contains("queued") && words.contains("lil dev notes work"),
            "{words}"
        );
        assert_eq!(*asked.borrow(), 0, "nothing is started");
        assert_eq!(store.get(&id).unwrap().1.state, State::Queued);
    }

    #[test] // spec: QA-095
    fn a_failed_start_is_said_in_words_without_its_error_code() {
        let (_tmp, store, app) = setup();
        let start = |_: &SpawnRequest| -> io::Result<()> { Err(io::Error::from_raw_os_error(5)) };
        let id = draft(&store, Size::Small);
        store.send(&id).unwrap();
        let words = after_move(&store, &id, &app, &start).unwrap().unwrap_err();
        assert_eq!(words, NOT_STARTED);
        for raw in ["os error", "(5)", "denied"] {
            assert!(!words.to_lowercase().contains(raw), "{words}");
        }
        assert_eq!(store.get(&id).unwrap().1.state, State::Queued);
    }

    #[test] // spec: QA-095
    fn the_app_starts_the_worker_when_a_small_note_waits() {
        let (_tmp, store, app) = setup();
        let asked = RefCell::new(0);
        let start = |_: &SpawnRequest| -> io::Result<()> {
            *asked.borrow_mut() += 1;
            Ok(())
        };
        // Nothing waits: a draft, a sent big note and an empty store start nothing.
        assert_eq!(at_start(&store, &app, &start), None);
        draft(&store, Size::Small);
        let big = draft(&store, Size::Big);
        store.send(&big).unwrap();
        assert_eq!(at_start(&store, &app, &start), None);
        assert_eq!(*asked.borrow(), 0);

        // A queued small note: one start.
        let small = draft(&store, Size::Small);
        store.send(&small).unwrap();
        assert_eq!(at_start(&store, &app, &start), Some(Ok(())));
        assert_eq!(*asked.borrow(), 1);

        // A small note waiting for the plan limit's reset has nothing else to start it either.
        store
            .set_state(&small, State::Running, "worker", None)
            .unwrap();
        store
            .set_state(&small, State::WaitingQuota, "worker", None)
            .unwrap();
        assert_eq!(at_start(&store, &app, &start), Some(Ok(())));
        assert_eq!(*asked.borrow(), 2);
    }

    #[test]
    fn the_apps_folder_is_this_programs() {
        let exe = std::env::current_exe().unwrap();
        assert_eq!(app_dir().as_deref(), exe.parent());
    }
}
