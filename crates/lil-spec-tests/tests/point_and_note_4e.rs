//! Plan 4e's Point and note from the outside: `lil note`, the note folder under the local data
//! folder, `note.json` v1, and the `lil dev notes` commands that the app's worker and the
//! orchestrator use (spec QA-092–QA-097; Appendix K "Note folder", "`note.json` v1", "States",
//! "`lil note` and `lil dev notes`"). Driven through the real `lil` on a test channel and the
//! files it writes (QA-018). Pointing itself (QA-091) happens inside app windows, which no stable
//! surface here reaches: the QML tests that cite it cover it.

use std::path::{Path, PathBuf};

use lil_testkit::{LilOutput, TestEnv};
use serde_json::Value;

/// Every field of `note.json` v1 (Appendix K).
const NOTE_V1_FIELDS: [&str; 15] = [
    "schema",
    "id",
    "created_utc",
    "sent_utc",
    "app",
    "kind",
    "size",
    "size_reason",
    "text",
    "picks",
    "windows",
    "context",
    "recent",
    "build",
    "capture_failed",
];

/// `<local dir>\dev-notes`, the one home of note folders (QA-094).
fn notes_dir(env: &TestEnv) -> PathBuf {
    env.env.local_dir().join("dev-notes")
}

/// The folders under [`notes_dir`], sorted; none while it doesn't exist.
fn note_folders(env: &TestEnv) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(notes_dir(env)) else {
        return Vec::new();
    };
    let mut folders: Vec<PathBuf> = entries
        .map(|e| e.expect("a dev-notes entry can't be read").path())
        .filter(|p| p.is_dir())
        .collect();
    folders.sort();
    folders
}

/// Runs `lil note` with `args` in `dir`, checks that it succeeded and made exactly one note
/// folder, and returns that folder.
fn make_note_in(env: &TestEnv, dir: &Path, args: &[&str]) -> PathBuf {
    let before = note_folders(env);
    let mut all = vec!["note"];
    all.extend_from_slice(args);
    let out = env.lil_in(dir, &all);
    assert_eq!(out.code, 0, "{out:?}");
    let made: Vec<PathBuf> = note_folders(env)
        .into_iter()
        .filter(|f| !before.contains(f))
        .collect();
    assert_eq!(made.len(), 1, "`lil note` made {made:?}: {out:?}");
    made.into_iter().next().unwrap()
}

/// [`make_note_in`] in the test's own folder.
fn make_note(env: &TestEnv, args: &[&str]) -> PathBuf {
    make_note_in(env, env.root(), args)
}

/// The folder's `note.json`, parsed.
fn note_json(folder: &Path) -> Value {
    let path = folder.join("note.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{} can't be read: {e}", path.display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("{} is not JSON ({e}): {text}", path.display()))
}

/// The folder's name: the note's id.
fn folder_id(folder: &Path) -> String {
    folder
        .file_name()
        .and_then(|n| n.to_str())
        .expect("a note folder's name is text")
        .to_string()
}

/// `dn_` and 12 lowercase hex characters (P4e-R5).
fn is_note_id(s: &str) -> bool {
    s.strip_prefix("dn_").is_some_and(|hex| {
        hex.len() == 12 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// `lil <args> --help`, checked to succeed: its stdout.
fn help(env: &TestEnv, args: &[&str]) -> String {
    let mut all = args.to_vec();
    all.push("--help");
    let out = env.lil(&all);
    assert_eq!(out.code, 0, "{out:?}");
    out.stdout
}

/// Whether a help text lists `name` as a subcommand: a line whose first word is `name`.
fn lists_command(help: &str, name: &str) -> bool {
    help.lines()
        .any(|line| line.split_whitespace().next() == Some(name))
}

/// The JSON objects `lil dev notes list` printed, one per line.
fn listed(out: &LilOutput) -> Vec<Value> {
    out.stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            serde_json::from_str(l)
                .unwrap_or_else(|e| panic!("a listed line is not JSON ({e}): {l}; {out:?}"))
        })
        .collect()
}

/// Every file under `dir`, at any depth.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for entry in std::fs::read_dir(&d).expect("a note folder can't be read") {
            let path = entry.expect("a note folder entry can't be read").path();
            if path.is_dir() {
                todo.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out
}

#[test] // spec: QA-092
fn a_note_has_one_of_three_kinds_and_is_locked_once_sent() {
    let env = TestEnv::new();
    for kind in ["change", "broken", "idea"] {
        let folder = make_note(&env, &["the tab label is cut off", "--kind", kind]);
        let note = note_json(&folder);
        assert_eq!(note["kind"], kind, "{note}");
        // `lil note` makes a big note and sends it at once.
        assert_eq!(note["size"], "big", "{note}");
        assert!(
            note["sent_utc"].is_string(),
            "a sent note has sent_utc: {note}"
        );
        let locked = std::fs::metadata(folder.join("note.json"))
            .expect("note.json can't be read")
            .permissions()
            .readonly();
        assert!(locked, "a sent note's note.json is read-only");
    }

    let before = note_folders(&env);
    let out = env.lil(&["note", "not a kind", "--kind", "question"]);
    assert_ne!(out.code, 0, "a fourth kind is refused: {out:?}");
    assert_eq!(note_folders(&env), before, "a refused kind made a note");
}

#[test] // spec: QA-093
fn a_note_json_holds_every_v1_field_and_the_attached_files() {
    let env = TestEnv::new();
    let attached = env.root().join("steps to repeat.txt");
    let bytes = b"open Review, then press A twice";
    std::fs::write(&attached, bytes).expect("the attachment can't be written");
    let attached_arg = attached.to_str().expect("the test folder's path is text");

    let folder = make_note(&env, &["the layout jumps", "--attach", attached_arg]);
    let note = note_json(&folder);
    for field in NOTE_V1_FIELDS {
        assert!(
            note.get(field).is_some(),
            "note.json lacks `{field}`: {note}"
        );
    }
    assert_eq!(note["schema"], 1, "{note}");
    assert_eq!(note["text"], "the layout jumps", "{note}");
    // `lil note` points at nothing: no picks and no window pictures.
    assert_eq!(note["picks"], Value::Array(Vec::new()), "{note}");
    assert_eq!(note["windows"], Value::Array(Vec::new()), "{note}");
    assert_eq!(note["capture_failed"], false, "{note}");
    for field in ["commit", "dirty", "channel", "plan_branch"] {
        assert!(
            note["build"].get(field).is_some(),
            "build lacks `{field}`: {note}"
        );
    }
    assert_eq!(
        note["build"]["channel"],
        env.env.channel().to_string(),
        "{note}"
    );

    let copies: Vec<PathBuf> = files_under(&folder)
        .into_iter()
        .filter(|f| std::fs::read(f).is_ok_and(|b| b == bytes))
        .collect();
    assert_eq!(
        copies.len(),
        1,
        "the attached file is copied in once: {copies:?}"
    );
}

#[test] // spec: QA-094
fn notes_live_in_local_data_under_dn_ids_and_never_in_the_checkout() {
    let env = TestEnv::new();
    let checkout = env.root().join("checkout");
    std::fs::create_dir_all(&checkout).expect("the checkout folder can't be made");
    std::fs::write(checkout.join("README.md"), b"a checkout").expect("README can't be written");

    let first = make_note_in(&env, &checkout, &["first"]);
    let second = make_note_in(&env, &checkout, &["second"]);
    for folder in [&first, &second] {
        assert_eq!(folder.parent(), Some(notes_dir(&env).as_path()));
        let id = folder_id(folder);
        assert!(is_note_id(&id), "`{id}` is not dn_ and 12 hex characters");
        assert_eq!(note_json(folder)["id"], id.as_str());
    }
    assert_ne!(folder_id(&first), folder_id(&second));

    let left: Vec<PathBuf> = std::fs::read_dir(&checkout)
        .expect("the checkout can't be read")
        .map(|e| e.expect("a checkout entry can't be read").path())
        .collect();
    assert_eq!(
        left,
        vec![checkout.join("README.md")],
        "`lil note` wrote into the folder it ran in"
    );
}

#[test] // spec: QA-095
fn the_worker_can_exit_when_idle() {
    let env = TestEnv::new();
    let text = help(&env, &["dev", "notes", "work"]);
    assert!(
        text.contains("--exit-when-idle"),
        "`lil dev notes work` takes --exit-when-idle (P4e-R9): {text}"
    );

    // With nothing queued, the worker exits once idle and makes no note (Appendix K).
    let out = env.lil(&["dev", "notes", "work", "--exit-when-idle", "1"]);
    assert_eq!(out.code, 0, "an idle worker exits with 0: {out:?}");
    assert!(
        note_folders(&env).is_empty(),
        "an idle worker made a note folder"
    );
}

#[test] // spec: QA-096
fn land_never_targets_main() {
    let env = TestEnv::new();
    let folder = make_note(&env, &["rename the flag's tooltip", "--kind", "change"]);
    let id = folder_id(&folder);
    let state = folder.join("state.json");
    let before = std::fs::read(&state).expect("a sent note has a state.json");

    let out = env.lil(&["dev", "notes", "land", &id, "--onto", "main"]);
    assert_ne!(out.code, 0, "landing onto main is refused: {out:?}");
    assert!(
        out.stderr.contains("main"),
        "the refusal names main: {out:?}"
    );
    assert_eq!(
        std::fs::read(&state).expect("state.json can't be read"),
        before,
        "a refused land changed the note's state"
    );
}

#[test] // spec: QA-097
fn lil_note_and_the_queue_commands() {
    let env = TestEnv::new();
    let notes = help(&env, &["dev", "notes"]);
    for command in ["work", "list", "mark", "land"] {
        assert!(
            lists_command(&notes, command),
            "`lil dev notes` lacks `{command}`: {notes}"
        );
    }
    let note = help(&env, &["note"]);
    for option in ["--kind", "--attach"] {
        assert!(note.contains(option), "`lil note` lacks {option}: {note}");
    }

    let id = folder_id(&make_note(&env, &["the queue sees this", "--kind", "idea"]));
    let big = env.lil(&["dev", "notes", "list", "--size", "big"]);
    assert_eq!(big.code, 0, "{big:?}");
    let ids: Vec<Value> = listed(&big).into_iter().map(|n| n["id"].clone()).collect();
    assert_eq!(ids, vec![Value::from(id.as_str())], "{big:?}");

    let small = env.lil(&["dev", "notes", "list", "--size", "small"]);
    assert_eq!(small.code, 0, "{small:?}");
    assert!(
        listed(&small).is_empty(),
        "a `lil note` note is big: {small:?}"
    );
}
