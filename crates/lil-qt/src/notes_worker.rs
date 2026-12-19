//! The note runner's start (QA-095, P4e-R9), Qt-free: the app starts the worker as
//! `lil.exe dev notes work --exit-when-idle 60` from its own folder, detached, with no console,
//! when it sends a small note, when the owner presses "Run checks" (QA-096, P4e-R13) and when
//! it starts with a small note or requested checks waiting. The bridge (`NotesBridge.send`,
//! `reply`, `resendMasked`, `runChecks` and `startWorker`) serves it to QML, with the checks'
//! status line (`checksStatus`) and the change the owner reads before them (`changeDiff`,
//! [`change_diff`]).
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

use lil_notes::checks::{ChecksState, checks_words};
use lil_notes::{NoteId, Size, State, Store};
use lil_platform::process::{SpawnRequest, spawn_detached};
use serde_json::{Value, json};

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
        tracing::warn!(answered = true, exe = %req.exe.display(), "the note runner isn't beside the app");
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
/// `waiting_quota`, or a proposed one's checks were asked for. `None` when there was nothing to
/// start.
pub fn at_start(store: &Store, app_dir: &Path, start: Start<'_>) -> Option<Result<(), String>> {
    let waits = store.list().iter().any(|n| {
        n.size == Size::Small
            && (matches!(n.state, State::Queued | State::WaitingQuota)
                || (n.state == State::Proposed
                    && store.checks_state(&n.id) == ChecksState::Requested))
    });
    waits.then(|| start_worker(app_dir, start))
}

/// "Run checks" (QA-096, P4e-R13), the owner's once they have read the change: asks for the
/// note's checks ([`Store::request_checks`]), then starts the worker, which runs them. `Err`,
/// in words, when the note isn't a proposed small note (nothing is written or started); else
/// how the worker's start went, the request kept either way.
pub fn run_checks(
    store: &Store,
    id: &NoteId,
    app_dir: &Path,
    start: Start<'_>,
) -> Result<Result<(), String>, String> {
    store.request_checks(id).map_err(|e| e.to_string())?;
    Ok(start_worker(app_dir, start))
}

/// Where the note's checks are, for the Point and note panel: `{state, words, files,
/// grabsLeftOut}`, `state` being `not_run`, `requested`, `running`, `passed` or `failed`,
/// `words` its status line, and `files` the changed files with their grab tests (`[{path,
/// grabs}]`; none for a part with no picture), from `run/checks.json`.
pub fn checks_status(store: &Store, id: &NoteId) -> Value {
    let state = store.checks_state(id);
    let name = match &state {
        ChecksState::NotRun => "not_run",
        ChecksState::Requested => "requested",
        ChecksState::Running => "running",
        ChecksState::Passed => "passed",
        ChecksState::Failed(_) => "failed",
    };
    let record = store.checks(id).unwrap_or_default();
    json!({
        "state": name,
        "words": checks_words(&state),
        "files": record.files,
        "grabsLeftOut": record.grabs_left_out,
    })
}

/// The change of the note `id` for the Point and note panel (QA-096, P4e-R13): `{text, hidden,
/// why}`, `text` the whole change read now from git in `checkout` (the checkout the note runner
/// works on) with every hidden character shown by its code ([`lil_notes::change_view`]),
/// `hidden` whether it holds any, and `why`, when `text` is empty, why it can't be shown, in
/// words. Never scrubbed: it stays on this PC and is only displayed.
pub fn change_diff(store: &Store, id: &NoteId, checkout: Option<&Path>) -> Value {
    let Some(checkout) = checkout else {
        return json!({
            "text": "",
            "hidden": false,
            "why": "Can't tell which checkout the note runner works on, so the change can't be \
                    read.",
        });
    };
    match lil_notes::change_view::change_view(store, id, checkout) {
        Ok(view) => json!({"text": view.text, "hidden": view.hidden, "why": ""}),
        Err(why) => json!({"text": "", "hidden": false, "why": why}),
    }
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

    use lil_notes::checks::ChecksState;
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

    #[test] // spec: QA-096
    fn run_checks_records_the_request_and_starts_the_worker() {
        let (_tmp, store, app) = setup();
        let asked: RefCell<Vec<SpawnRequest>> = RefCell::new(Vec::new());
        let start = |req: &SpawnRequest| -> io::Result<()> {
            asked.borrow_mut().push(req.clone());
            Ok(())
        };
        let id = draft(&store, Size::Small);
        store.send(&id).unwrap();
        store.move_as(&id, State::Running, "worker", None).unwrap();
        store.move_as(&id, State::Proposed, "worker", None).unwrap();
        // The commit the runner records when it proposes: a request is for it.
        std::fs::write(
            store.note_dir(&id).join("commit.json"),
            r#"{"commit": "0123456789abcdef0123456789abcdef01234567"}"#,
        )
        .unwrap();
        assert_eq!(checks_status(&store, &id)["state"], "not_run");

        assert_eq!(run_checks(&store, &id, &app, &start), Ok(Ok(())));
        assert_eq!(store.checks_state(&id), ChecksState::Requested);
        assert_eq!(store.get(&id).unwrap().1.state, State::Proposed);
        let asked_now = asked.borrow().clone();
        assert_eq!(asked_now.len(), 1);
        let args: Vec<&str> = asked_now[0]
            .args
            .iter()
            .map(|a| a.to_str().unwrap())
            .collect();
        assert_eq!(args, ARGS);
        assert_eq!(checks_status(&store, &id)["state"], "requested");
        // A worker that didn't start: the request stays, and the start's words come back.
        let failing = |_: &SpawnRequest| -> io::Result<()> { Err(io::Error::other("no")) };
        assert_eq!(
            run_checks(&store, &id, &app, &failing),
            Ok(Err(NOT_STARTED.to_string()))
        );
        assert_eq!(store.checks_state(&id), ChecksState::Requested);
        // At the app's start, requested checks start the worker too.
        assert_eq!(at_start(&store, &app, &start), Some(Ok(())));
        assert_eq!(asked.borrow().len(), 2);
    }

    #[test] // spec: QA-096
    fn run_checks_on_a_note_that_isnt_proposed_is_refused_and_starts_nothing() {
        let (_tmp, store, app) = setup();
        let asked = RefCell::new(0);
        let start = |_: &SpawnRequest| -> io::Result<()> {
            *asked.borrow_mut() += 1;
            Ok(())
        };
        let id = draft(&store, Size::Small);
        store.send(&id).unwrap();
        let words = run_checks(&store, &id, &app, &start).unwrap_err();
        assert!(
            words.contains("queued") && words.contains("proposed"),
            "{words}"
        );
        assert_eq!(*asked.borrow(), 0, "nothing is started");
        assert_eq!(store.checks_state(&id), ChecksState::NotRun);
    }

    #[test] // spec: QA-096
    fn the_checks_status_line_says_where_they_are() {
        let (_tmp, store, _app) = setup();
        let id = draft(&store, Size::Small);
        store.send(&id).unwrap();
        store.move_as(&id, State::Running, "worker", None).unwrap();
        store.move_as(&id, State::Proposed, "worker", None).unwrap();
        assert_eq!(
            checks_status(&store, &id)["words"],
            "Checks not run yet. Read the change, then run them."
        );
        let run = store.note_dir(&id).join("run");
        std::fs::create_dir_all(&run).unwrap();
        let write = |value: serde_json::Value| {
            std::fs::write(run.join("checks.json"), value.to_string()).unwrap();
        };
        write(json!({"schema": 1, "state": "running"}));
        assert_eq!(
            checks_status(&store, &id)["words"],
            "Checks running\u{2026}"
        );
        write(json!({
            "schema": 1,
            "state": "passed",
            "files": [
                {"path": "apps/lil-ui-kit/qml/A.qml", "grabs": ["grab_a"]},
                {"path": "apps/lil-ui-kit/qml/B.qml", "grabs": []}
            ]
        }));
        let status = checks_status(&store, &id);
        assert_eq!(status["state"], "passed");
        assert_eq!(status["words"], "Checks passed");
        assert_eq!(status["files"][1]["path"], "apps/lil-ui-kit/qml/B.qml");
        assert_eq!(status["files"][1]["grabs"], json!([]));
        write(json!({"schema": 1, "state": "failed", "detail": "the suite tst_a failed"}));
        assert_eq!(
            checks_status(&store, &id)["words"],
            "Checks failed: the suite tst_a failed"
        );
    }

    #[test] // spec: QA-096
    fn the_change_says_in_words_why_it_cant_be_shown() {
        let (tmp, store, _app) = setup();
        let id = draft(&store, Size::Small);
        store.send(&id).unwrap();
        // No checkout to read it from.
        let none = change_diff(&store, &id, None);
        assert_eq!(none["text"], "");
        assert_eq!(none["hidden"], false);
        let words = none["why"].as_str().unwrap();
        assert!(words.contains("checkout"), "{words}");
        // A note with no change recorded by the runner.
        let unread = change_diff(&store, &id, Some(tmp.path()));
        assert_eq!(unread["text"], "");
        let words = unread["why"].as_str().unwrap();
        assert!(words.contains("no change"), "{words}");
    }

    #[test]
    fn the_apps_folder_is_this_programs() {
        let exe = std::env::current_exe().unwrap();
        assert_eq!(app_dir().as_deref(), exe.parent());
    }
}
