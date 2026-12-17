//! The orchestrator's queue (QA-096, QA-097; P4e-R11; Appendix K, "`lil note` and `lil dev
//! notes`"): `lil dev notes list` and `mark`, with `mark --link`. Every test uses a temporary
//! notes folder.

use std::time::{Duration, Instant};

use lil_notes::cli::{list_lines, mark_move};
use lil_notes::{BuildStamp, Kind, Note, NoteError, NoteId, Recent, Size, State, Store};
use serde_json::{Value, json};

fn store() -> (tempfile::TempDir, Store) {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(tmp.path().join("dev-notes"));
    (tmp, store)
}

/// A saved draft of `kind` and `size`, made the `n`th, so the list's order is known.
fn draft(store: &Store, kind: Kind, size: Size, n: u32) -> NoteId {
    let note = Note {
        schema: 1,
        id: NoteId::new(),
        created_utc: format!("2026-12-14T10:00:{n:02}Z"),
        sent_utc: None,
        app: "lil-image".into(),
        kind,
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

/// Puts the note in `state` at `size` now, as a hand-written `state.json`.
fn put(store: &Store, id: &NoteId, state: State, size: Size) {
    let record = json!({
        "state": state, "size": size, "by": "app", "utc": "2026-12-14T00:00:00Z",
        "link": null, "detail": null, "masked": false,
    });
    std::fs::write(
        store.note_dir(id).join("state.json"),
        serde_json::to_vec_pretty(&record).unwrap(),
    )
    .unwrap();
}

fn state_json(store: &Store, id: &NoteId) -> Value {
    serde_json::from_slice(&std::fs::read(store.note_dir(id).join("state.json")).unwrap()).unwrap()
}

#[test] // spec: QA-096, QA-097
fn list_filters_by_size_and_state() {
    let (_tmp, store) = store();
    let queued_big = draft(&store, Kind::Idea, Size::Big, 1);
    store.send(&queued_big).unwrap();
    let taken_big = draft(&store, Kind::Broken, Size::Big, 2);
    store.send(&taken_big).unwrap();
    mark_move(&store, &taken_big, State::Taken, None, None).unwrap();
    let queued_small = draft(&store, Kind::Change, Size::Small, 3);
    store.send(&queued_small).unwrap();
    // Sent small, then escalated: big now, though note.json says small.
    let escalated = draft(&store, Kind::Change, Size::Small, 4);
    store.send(&escalated).unwrap();
    put(&store, &escalated, State::Escalated, Size::Big);
    let a_draft = draft(&store, Kind::Change, Size::Small, 5);

    let ids = |size: Option<Size>, state: Option<State>| -> Vec<String> {
        list_lines(&store, size, state)
            .unwrap()
            .iter()
            .map(|line| {
                let v: Value = serde_json::from_str(line).unwrap();
                // One JSON object per line, with at least id, kind, size and state.
                for key in ["id", "kind", "size", "state"] {
                    assert!(v.get(key).is_some(), "{key}: {line}");
                }
                assert!(!line.contains('\n'));
                v["id"].as_str().unwrap().to_string()
            })
            .collect()
    };
    let s = |ids: &[&NoteId]| -> Vec<String> { ids.iter().map(|id| id.to_string()).collect() };
    // Everything, oldest first.
    assert_eq!(
        ids(None, None),
        s(&[&queued_big, &taken_big, &queued_small, &escalated, &a_draft])
    );
    // The orchestrator's queue: big notes by their size now.
    assert_eq!(
        ids(Some(Size::Big), None),
        s(&[&queued_big, &taken_big, &escalated])
    );
    assert_eq!(ids(Some(Size::Small), None), s(&[&queued_small, &a_draft]));
    assert_eq!(
        ids(None, Some(State::Queued)),
        s(&[&queued_big, &queued_small])
    );
    assert_eq!(ids(Some(Size::Big), Some(State::Queued)), s(&[&queued_big]));
    assert_eq!(
        ids(Some(Size::Big), Some(State::Escalated)),
        s(&[&escalated])
    );
    assert!(ids(Some(Size::Small), Some(State::Taken)).is_empty());
    // The size and state a line shows are state.json's.
    let line = list_lines(&store, None, Some(State::Escalated)).unwrap();
    let v: Value = serde_json::from_str(&line[0]).unwrap();
    assert_eq!(
        (v["size"].as_str(), v["state"].as_str()),
        (Some("big"), Some("escalated"))
    );
    assert_eq!(v["kind"], "change");
}

/// The orchestrator's moves, written out from Appendix K's "Who makes each move": (size now,
/// from, to).
const ORCHESTRATORS: &[(Size, State, State)] = {
    use Size::{Big, Small};
    use State::*;
    &[
        (Small, Approved, Landed),
        (Small, Approved, Escalated),
        (Small, Approved, Rejected),
        (Big, Queued, Taken),
        (Big, Escalated, Taken),
        (Big, Taken, WaitingOwner),
        (Big, Taken, Building),
        (Big, Taken, InReview),
        (Big, Taken, Landed),
        (Big, WaitingOwner, Building),
        (Big, WaitingOwner, InReview),
        (Big, WaitingOwner, Landed),
        (Big, Building, InReview),
        (Big, Building, Landed),
        (Big, InReview, Landed),
        (Big, InReview, Building),
        (Big, Queued, Rejected),
        (Big, Escalated, Rejected),
        (Big, Taken, Rejected),
        (Big, WaitingOwner, Rejected),
        (Big, Building, Rejected),
        (Big, InReview, Rejected),
    ]
};

#[test] // spec: QA-096, QA-097
fn mark_follows_the_state_table() {
    let (_tmp, store) = store();
    let link = "https://example.invalid/pr/42";
    let mut made = 0;
    for size in [Size::Small, Size::Big] {
        let id = draft(&store, Kind::Change, size, 1);
        for from in State::ALL {
            for to in State::ALL {
                put(&store, &id, from, size);
                let before = std::fs::read(store.note_dir(&id).join("state.json")).unwrap();
                let expected = ORCHESTRATORS.contains(&(size, from, to));
                match mark_move(&store, &id, to, Some("on it"), Some(link)) {
                    Ok(()) => {
                        assert!(expected, "{size} {from} -> {to} was made");
                        made += 1;
                        let v = state_json(&store, &id);
                        assert_eq!(v["state"], to.as_str());
                        assert_eq!(v["by"], "orchestrator");
                        assert_eq!(v["detail"], "on it");
                        // The link is kept as the plain text it was given.
                        assert_eq!(v["link"], link);
                        let now = if to == State::Escalated {
                            Size::Big
                        } else {
                            size
                        };
                        assert_eq!(v["size"], now.to_string());
                    }
                    Err(e) => {
                        assert!(!expected, "{size} {from} -> {to} was refused: {e}");
                        // Refused with a plain message; nothing changed, the link included.
                        assert!(
                            e.to_string().contains(&format!("`{to}`")) || from == State::Draft,
                            "{e}"
                        );
                        assert_eq!(
                            std::fs::read(store.note_dir(&id).join("state.json")).unwrap(),
                            before,
                            "{size} {from} -> {to}"
                        );
                    }
                }
            }
        }
    }
    assert_eq!(made, ORCHESTRATORS.len());

    // A later move keeps the link; a move without one leaves it as it was.
    let id = draft(&store, Kind::Idea, Size::Big, 2);
    store.send(&id).unwrap();
    mark_move(&store, &id, State::Taken, None, Some("plan 4f, task 3")).unwrap();
    mark_move(&store, &id, State::Building, Some("started"), None).unwrap();
    let v = state_json(&store, &id);
    assert_eq!(
        (v["state"].as_str(), v["link"].as_str()),
        (Some("building"), Some("plan 4f, task 3"))
    );
    // Text that looks like markup stays text.
    mark_move(
        &store,
        &id,
        State::InReview,
        None,
        Some("<a href=\"x\">PR</a>"),
    )
    .unwrap();
    assert_eq!(state_json(&store, &id)["link"], "<a href=\"x\">PR</a>");
}

#[test] // spec: QA-096
fn a_link_is_set_under_the_note_lock() {
    let (_tmp, store) = store();
    let id = draft(&store, Kind::Idea, Size::Big, 1);
    store.send(&id).unwrap();
    let path = store.note_dir(&id).join("state.json");
    let before = std::fs::read(&path).unwrap();
    // Another program holds the note's lock: setting the link waits for it, then gives up.
    let lock = store.note_dir(&id).join("note.lock");
    let held = lil_platform::fs::try_lock_exclusive(&lock)
        .unwrap()
        .unwrap();
    let started = Instant::now();
    let err = store
        .set_link(&id, "https://example.invalid/pr/1")
        .unwrap_err();
    assert!(
        started.elapsed() >= Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert!(matches!(err, NoteError::LockTimeout(_)), "{err}");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    // Released: the link is set, and nothing else of state.json changes.
    drop(held);
    store.set_link(&id, "https://example.invalid/pr/1").unwrap();
    let mut v = state_json(&store, &id);
    assert_eq!(v["link"], "https://example.invalid/pr/1");
    let mut was: Value = serde_json::from_slice(&before).unwrap();
    v["link"] = Value::Null;
    was["link"] = Value::Null;
    assert_eq!(v, was);
    // A note that isn't there has no link to set.
    let missing = NoteId::parse("dn_0123456789ab").unwrap();
    assert!(matches!(
        store.set_link(&missing, "x"),
        Err(NoteError::NotFound(_))
    ));
}

#[test] // spec: QA-096
fn send_refuses_a_move_that_isnt_theirs() {
    let (_tmp, store) = store();
    // A small note that says `lil note` made it: `lil` sends only big notes.
    let id = draft(&store, Kind::Change, Size::Small, 1);
    let note_path = store.note_dir(&id).join("note.json");
    let mut note: Value = serde_json::from_slice(&std::fs::read(&note_path).unwrap()).unwrap();
    note["app"] = json!("lil");
    std::fs::write(&note_path, serde_json::to_vec_pretty(&note).unwrap()).unwrap();
    let state_path = store.note_dir(&id).join("state.json");
    let (note_before, state_before) = (
        std::fs::read(&note_path).unwrap(),
        std::fs::read(&state_path).unwrap(),
    );
    let err = store.send(&id).unwrap_err();
    assert!(
        matches!(
            &err,
            NoteError::NotTheirMove { by, size: Size::Small, from: State::Draft, to: State::Queued }
                if by == "lil"
        ),
        "{err}"
    );
    // Nothing changed: still a draft, not stamped as sent.
    assert_eq!(std::fs::read(&state_path).unwrap(), state_before);
    assert_eq!(std::fs::read(&note_path).unwrap(), note_before);
    assert_eq!(store.get(&id).unwrap().1.state, State::Draft);
}
