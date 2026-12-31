//! The Generate panel's own state (plan FP; Appendix J "App state"):
//! `<local dir>\shell\generate.json`, one for every app that shows the panel
//! ([`crate::shared_state`]), `{"version": 1, "prompt", "negative", "width", "height", "seed_mode",
//! "seed", "count", "profile", "new_round", "last": {"job_id", "workspace"}}`: what the fields held
//! last, and the last job with the id of the workspace it was asked for in.
//!
//! **The prompt is private.** It is in this file and in the call to `image.generate`, nowhere else,
//! so nothing here says what the file or a refused update holds: no error, no log line and no
//! report (a JSON error can quote the text it stopped at, so it isn't passed on). A field that isn't
//! its shape is left out, with a line that names the field alone, and so is a field this build
//! doesn't know, when the file is written: it holds the fields above and nothing else.
//!
//! Setting a file aside, a file that can't be read, and the writes are the shared panels' own
//! ([`crate::state_file`]).

use std::io;
use std::path::Path;

use lil_protocol::codes::APP_STATE_UNUSABLE;
use serde_json::{Map, Value};

use crate::diagnostics::{self, At};
use crate::state_file::StateFile;

/// The `version` this build reads and writes.
pub const GENERATE_VERSION: u64 = 1;

/// The file's name in the shared panels' state folder.
pub const GENERATE_FILE: &str = "generate.json";

const FILE: StateFile = StateFile {
    name: GENERATE_FILE,
    load_op: "generate_state.load",
    kept: "Generate panel's state",
    title: "The Generate panel's state",
};

/// The largest seed `image.generate` takes: what a JSON number holds exactly, 2^53 - 1.
const MAX_SEED: u64 = (1 << 53) - 1;

/// Whether a value is a field's shape.
type Fits = fn(&Value) -> bool;

/// The fields kept, and what each one's value has to be.
const FIELDS: [(&str, Fits); 10] = [
    ("prompt", Value::is_string),
    ("negative", Value::is_string),
    ("width", is_side),
    ("height", is_side),
    ("seed_mode", |v| v == "random" || v == "fixed"),
    ("seed", |v| v.as_u64().is_some_and(|n| n <= MAX_SEED)),
    ("count", |v| {
        v.as_u64().is_some_and(|n| (1..=8).contains(&n))
    }),
    ("profile", Value::is_string),
    ("new_round", Value::is_boolean),
    ("last", is_last),
];

fn is_side(v: &Value) -> bool {
    v.as_u64().is_some_and(|n| (1..=1 << 16).contains(&n))
}

/// The last job: exactly its id and its workspace's.
fn is_last(v: &Value) -> bool {
    v.as_object().is_some_and(|last| {
        last.len() == 2
            && ["job_id", "workspace"]
                .iter()
                .all(|key| last.get(*key).is_some_and(Value::is_string))
    })
}

/// The fields of `from` that are kept ([`FIELDS`]).
fn fields(mut from: Map<String, Value>) -> Map<String, Value> {
    let mut kept = Map::new();
    for (field, fits) in FIELDS {
        match from.remove(field) {
            None | Some(Value::Null) => {}
            Some(value) if fits(&value) => {
                kept.insert(field.to_string(), value);
            }
            Some(_) => {
                tracing::info!(
                    field,
                    "a field of the Generate panel's state isn't its shape, so it is left out"
                );
            }
        }
    }
    kept
}

fn read(dir: &Path) -> Option<Option<Map<String, Value>>> {
    FILE.read(dir, |text| {
        serde_json::from_str::<Map<String, Value>>(text)
            .ok()
            .filter(|file| file.get("version").and_then(Value::as_u64) == Some(GENERATE_VERSION))
    })
}

/// The fields kept in the state folder `dir`, each one that has a value; none when there is no
/// file, when it doesn't parse or has another version (it is set aside first), or when it can't be
/// read.
pub fn load(dir: &Path) -> Map<String, Value> {
    read(dir).flatten().map(fields).unwrap_or_default()
}

/// Writes `state`, the panel's fields as a JSON object, to `generate.json` in `dir`, in place of
/// what it held. A write that fails is reported (`app.state_unusable`, Appendix M "App reports"),
/// since the panel only logs why; the next one that works passes.
///
/// # Errors
/// Why it wasn't written: `state` isn't an object, the file is there and couldn't be read, or the
/// write failed. It never says what `state` or the file holds.
pub fn save(dir: &Path, state: &str) -> io::Result<()> {
    let Ok(state) = serde_json::from_str::<Map<String, Value>>(state) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the Generate panel's state isn't a JSON object",
        ));
    };
    if read(dir).is_none() {
        return Err(FILE.unread());
    }
    let mut file = fields(state);
    file.insert("version".to_string(), GENERATE_VERSION.into());
    let at = At::file("generate_state.save", &dir.join(FILE.name));
    let written = FILE.write(dir, &file);
    match &written {
        Ok(()) => diagnostics::passed(&APP_STATE_UNUSABLE, &at),
        Err(e) => {
            tracing::warn!(error = %e, "the {} wasn't saved", FILE.kept);
            diagnostics::report(
                &APP_STATE_UNUSABLE,
                &at,
                "The Generate panel's state can't be saved.",
                diagnostics::io_data(e),
            );
        }
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    use crate::diagnostics::test_route::capture;
    use crate::test_log::Everything;

    fn names(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }

    /// Every field with a value.
    fn full() -> Value {
        json!({
            "prompt": "a red cube on a table",
            "negative": "a blue ball",
            "width": 832,
            "height": 1216,
            "seed_mode": "fixed",
            "seed": MAX_SEED,
            "count": 4,
            "profile": "anima",
            "new_round": true,
            "last": {"job_id": "job_1", "workspace": "0123456789abcdef"},
        })
    }

    #[test] // spec: APP-157
    fn generate_json_round_trips_and_holds_nothing_else() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("shell");
        assert!(load(&dir).is_empty(), "nothing yet");
        assert!(!dir.exists(), "asking writes nothing");

        let mut sent = full();
        sent["history"] = json!(["an older prompt"]);
        save(&dir, &sent.to_string()).unwrap();
        assert_eq!(Value::Object(load(&dir)), full());
        let mut file = full();
        file["version"] = json!(1);
        let text = std::fs::read_to_string(dir.join("generate.json")).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), file);

        // A write replaces the whole set: an empty prompt is kept as one, what is left out goes.
        save(&dir, r#"{"prompt": "", "seed": null}"#).unwrap();
        assert_eq!(Value::Object(load(&dir)), json!({"prompt": ""}));
    }

    #[test] // spec: APP-157
    fn a_field_that_isnt_its_shape_is_left_out_alone() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        for (field, value) in [
            ("prompt", json!(7)),
            ("width", json!(0)),
            ("height", json!(-1)),
            ("seed_mode", json!("sometimes")),
            ("seed", json!(MAX_SEED + 1)),
            ("count", json!(9)),
            ("new_round", json!("yes")),
            ("last", json!({"job_id": "job_1"})),
            ("last", json!({"job_id": "job_1", "workspace": 7})),
            (
                "last",
                json!({"job_id": "job_1", "workspace": "w", "prompt": "x"}),
            ),
        ] {
            let mut file = full();
            file["version"] = json!(1);
            file[field] = value;
            std::fs::write(dir.join("generate.json"), file.to_string()).unwrap();
            let mut want = full();
            want.as_object_mut().unwrap().remove(field);
            assert_eq!(Value::Object(load(dir)), want, "{field}");
        }
        assert_eq!(names(dir), ["generate.json"], "nothing was set aside");
    }

    /// A write that fails is one report, and the next one that works passes it.
    #[test] // spec: APP-157, QA-106
    fn a_write_that_fails_is_reported() {
        let root = tempfile::tempdir().unwrap();
        // A file stands where the folder should be.
        let dir = root.path().join("shell");
        std::fs::write(&dir, "").unwrap();
        let of_the_save = |reports: Vec<Value>| -> Vec<Value> {
            let ours = |r: &Value| r["op"] == "generate_state.save";
            reports.into_iter().filter(ours).collect()
        };
        let (refused, reports) = capture(|| save(&dir, r#"{"count": 2}"#));
        refused.unwrap_err();
        let reports = of_the_save(reports);
        assert_eq!(reports.len(), 1, "{reports:?}");
        assert_eq!(reports[0]["code"], "app.state_unusable");
        assert_eq!(reports[0]["place"], "file:generate.json");
        assert_eq!(
            reports[0]["message"],
            "The Generate panel's state can't be saved."
        );

        std::fs::remove_file(&dir).unwrap();
        let (saved, reports) = capture(|| save(&dir, r#"{"count": 2}"#));
        saved.unwrap();
        let reports = of_the_save(reports);
        assert!(
            reports.iter().all(|r| r.get("code").is_none()),
            "{reports:?}"
        );
        assert_eq!(Value::Object(load(&dir)), json!({"count": 2}));
    }

    /// The prompt is private: a file that can't be used (another version, text that isn't JSON, one
    /// cut in the middle of the prompt) is set aside, an update that isn't an object is refused and
    /// a file that can't be read is left alone, and no log line at any level, no report and no error
    /// says what any of them held.
    #[test] // spec: APP-157, QA-084
    fn a_file_or_an_update_that_cant_be_used_is_never_quoted() {
        const PROMPT: &str = "a secret red cube";
        let everything = Everything::default();
        let mut errors = String::new();
        let ((), reports) = capture(|| {
            tracing::subscriber::with_default(everything.clone(), || {
                tracing::info!("the capture works");
                for (n, bytes) in [
                    (1, format!(r#"{{"version": 2, "prompt": "{PROMPT}"}}"#)),
                    (2, PROMPT.to_string()),
                    (3, format!(r#"{{"version": 1, "prompt": "{PROMPT}"#)),
                    (4, format!(r#"{{"version": 1, "{PROMPT}": 1, }}"#)),
                    (5, format!(r#"["{PROMPT}"]"#)),
                ] {
                    let root = tempfile::tempdir().unwrap();
                    let dir = root.path();
                    std::fs::write(dir.join("generate.json"), &bytes).unwrap();
                    assert!(load(dir).is_empty(), "case {n}");
                    let set = names(dir);
                    assert!(
                        set.len() == 1 && set[0].starts_with("generate.json.bad-"),
                        "case {n}: {set:?}"
                    );
                    // The same text as an update; the good one after it is written.
                    if n != 1 {
                        errors += &format!("{}\n", save(dir, &bytes).unwrap_err());
                    }
                    save(dir, r#"{"count": 2}"#).unwrap();
                    assert_eq!(Value::Object(load(dir)), json!({"count": 2}), "case {n}");
                }
                // Fields that aren't their shape.
                let root = tempfile::tempdir().unwrap();
                let odd = json!({"prompt": [PROMPT], "seed_mode": PROMPT, "last": PROMPT});
                save(root.path(), &odd.to_string()).unwrap();
                // A folder in the file's place can't be read, so it isn't written over.
                let root = tempfile::tempdir().unwrap();
                std::fs::create_dir(root.path().join("generate.json")).unwrap();
                assert!(load(root.path()).is_empty());
                let update = json!({"prompt": PROMPT}).to_string();
                let e = save(root.path(), &update).unwrap_err();
                assert_eq!(
                    e.to_string(),
                    "the Generate panel's state couldn't be read, so it isn't written over"
                );
                assert!(root.path().join("generate.json").is_dir(), "left as it was");
            });
        });
        let said = everything.text();
        assert!(said.contains("the capture works"), "{said}");
        let failed: Vec<&Value> = reports.iter().filter(|r| r.get("code").is_some()).collect();
        assert_eq!(failed.len(), 2, "{failed:?}");
        assert_eq!(failed[0]["place"], "file:generate.json");
        assert_eq!(failed[0]["op"], "generate_state.load");
        assert_eq!(
            failed[0]["message"],
            "The Generate panel's state can't be read."
        );
        assert_eq!(errors.lines().count(), 4);
        let reports = Value::from(reports).to_string();
        for (what, text) in [
            ("the log", said),
            ("a report", reports),
            ("an error", errors),
        ] {
            for word in ["secret", "cube"] {
                assert!(!text.contains(word), "{what} holds the prompt");
            }
        }
    }
}
