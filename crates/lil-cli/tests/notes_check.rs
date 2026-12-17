//! `lil dev notes check <id>`, "Run checks" from the command line (QA-096, P4e-R13): it asks for
//! a proposed small note's checks, which the worker runs, and says who runs them; any other note
//! is refused in plain words and nothing is written. The real `lil`, on a test channel under a
//! temporary root; no worker and no `claude` runs.

use lil_notes::{BuildStamp, Kind, Note, NoteId, Recent, Size, State, Store};
use lil_testkit::TestEnv;

/// A sent small note in `store`, moved by the worker to `to` (`queued` leaves it as sent); a
/// proposed one has the commit the runner records (`commit.json`), which a request is for.
fn small_note(store: &Store, to: &[State]) -> NoteId {
    let note = Note {
        schema: 1,
        id: NoteId::new(),
        created_utc: "2026-12-15T10:00:00Z".into(),
        sent_utc: None,
        app: "lil-image".into(),
        kind: Kind::Change,
        size: Size::Small,
        size_reason: "One pointed part on a change.".into(),
        text: "Make the label bold.".into(),
        picks: Vec::new(),
        windows: Vec::new(),
        context: serde_json::json!({}),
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
    store.send(&note.id).unwrap();
    for state in to {
        store.move_as(&note.id, *state, "worker", None).unwrap();
    }
    if to.contains(&State::Proposed) {
        std::fs::write(
            store.note_dir(&note.id).join("commit.json"),
            r#"{"commit": "0123456789abcdef0123456789abcdef01234567"}"#,
        )
        .unwrap();
    }
    note.id
}

#[test] // spec: QA-096
fn check_asks_for_a_proposed_notes_checks_and_refuses_any_other() {
    let env = TestEnv::new();
    let store = Store::open(env.env.dev_notes_dir());
    let proposed = small_note(&store, &[State::Running, State::Proposed]);
    let queued = small_note(&store, &[]);
    let check = |id: &NoteId| {
        env.lil_in_with(
            env.root(),
            &["dev", "notes", "check", id.as_str()],
            &[],
            None,
        )
    };

    let out = check(&proposed);
    assert_eq!(out.code, 0, "{out:?}");
    // No worker holds the lock: the owner is told to start one.
    assert!(out.stdout.contains("lil dev notes work"), "{out:?}");
    assert_eq!(
        store.checks_state(&proposed),
        lil_notes::checks::ChecksState::Requested
    );
    assert_eq!(store.get(&proposed).unwrap().1.state, State::Proposed);

    // A worker holding the lock runs them next.
    let _held = lil_platform::fs::try_lock_exclusive(&store.dir().join("worker.lock"))
        .unwrap()
        .unwrap();
    let out = check(&proposed);
    assert_eq!(out.code, 0, "{out:?}");
    assert!(out.stdout.contains("runs them next"), "{out:?}");

    // A queued note is refused in words, and nothing is written.
    let out = check(&queued);
    assert_eq!(out.code, 1, "{out:?}");
    assert!(
        out.stderr.contains("queued") && out.stderr.contains("proposed"),
        "{out:?}"
    );
    assert_eq!(
        store.checks_state(&queued),
        lil_notes::checks::ChecksState::NotRun
    );
    assert_eq!(store.get(&queued).unwrap().1.state, State::Queued);
}
