//! What the Point and note panel reads of a note's folder beyond `note.json` and `state.json`
//! (QA-096; Appendix K, "Note folder"), read-only: a checked path to one of the note's files,
//! the before and after pictures of its run, the text of `run/report.json` and `run/diff.patch`,
//! and the last lines of `run/log.jsonl` in words.
//!
//! Every path handed out is checked to be a file inside the note's own folder (or its `run/`)
//! first ([`Store::note_file`]): the app builds no path of its own.
//!
//! `run/` is the runner's (Task 10). The log's lines are its own (`notes.note_restored`,
//! `lil_text`) and `claude`'s `stream-json` events, as `p4e-task10`'s `runner.rs` and `claude.rs`
//! write them; [`run_log_words`] is the one reader of them here, to be reconciled with Task 10's
//! constants when both land.

use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use crate::{NoteError, NoteId, Result, Scrubber, Store};

/// The runner worktree's folder name, beside the checkout (P4e-R6; Task 10's
/// `cli::RUNNER_WORKTREE`): a path in it is shown from the worktree's root.
const RUNNER_WORKTREE: &str = "lilith-notes-runner";

/// The longest line of progress, in characters; a longer one is cut with "…".
pub const WORDS_MAX_CHARS: usize = 160;

/// How much of the log's end is read for its last lines.
const LOG_TAIL_BYTES: u64 = 256 * 1024;

/// The type of the line the runner writes for each other note it put back (Task 10's
/// `NOTE_RESTORED`).
const NOTE_RESTORED: &str = "notes.note_restored";

/// One pair of a run's pictures: `run/before-<n>.png` and `run/after-<n>.png`, each checked,
/// `None` when the run has no such file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunPicture {
    pub n: u32,
    pub before: Option<PathBuf>,
    pub after: Option<PathBuf>,
}

impl Store {
    /// The path of `name`, a file of the note's folder (`pick-1.png`) or of its `run/`
    /// (`run/after-1.png`), once it is checked to be a file inside that folder: anything else (a
    /// `..`, a drive or root, a deeper folder, a link out of the folder, a note folder that is
    /// itself a link out of the store, a folder, a missing file) is refused with
    /// [`NoteError::Outside`]. The path is the resolved one. A hard link to a file outside the
    /// folder looks like a file of it: a known limit (only a local process can make one).
    pub fn note_file(&self, id: &NoteId, name: &str) -> Result<PathBuf> {
        let outside = || NoteError::Outside {
            id: id.clone(),
            name: name.to_string(),
        };
        let parts: Vec<Component<'_>> = Path::new(name).components().collect();
        let plain = parts.iter().all(|c| matches!(c, Component::Normal(_)));
        let shape = match parts.as_slice() {
            [_] => true,
            [Component::Normal(first), _] => *first == "run",
            _ => false,
        };
        if !plain || !shape {
            return Err(outside());
        }
        let folder = self.dir().join(id.as_str());
        let real_folder = folder
            .canonicalize()
            .map_err(|_| NoteError::NotFound(id.clone()))?;
        // The note's folder itself must be the store's: not a link or junction out of it.
        let real_store = self
            .dir()
            .canonicalize()
            .map_err(|_| NoteError::NotFound(id.clone()))?;
        if real_folder != real_store.join(id.as_str()) {
            return Err(outside());
        }
        let real = folder.join(name).canonicalize().map_err(|_| outside())?;
        if !real.starts_with(&real_folder) || !real.is_file() {
            return Err(outside());
        }
        // The resolved path, so a later read can't be led elsewhere by a name it resolves again.
        Ok(plain_path(real))
    }

    /// The run's before and after pictures, by their number, each checked by
    /// [`Store::note_file`]; empty when the note has no `run/` yet.
    pub fn run_pictures(&self, id: &NoteId) -> Result<Vec<RunPicture>> {
        let run = self.dir().join(id.as_str()).join("run");
        let Ok(entries) = std::fs::read_dir(&run) else {
            return Ok(Vec::new());
        };
        let mut pictures: Vec<RunPicture> = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some((after, n)) = picture_number(name) else {
                continue;
            };
            let Ok(path) = self.note_file(id, &format!("run/{name}")) else {
                continue;
            };
            let at = match pictures.iter().position(|p| p.n == n) {
                Some(at) => at,
                None => {
                    pictures.push(RunPicture {
                        n,
                        before: None,
                        after: None,
                    });
                    pictures.len() - 1
                }
            };
            if after {
                pictures[at].after = Some(path);
            } else {
                pictures[at].before = Some(path);
            }
        }
        pictures.sort_by_key(|p| p.n);
        Ok(pictures)
    }

    /// The text of `run/<name>` (such as `report.json` or `diff.patch`), its first `max` bytes
    /// read as UTF-8; `None` when the run has no such file. The name is checked as
    /// [`Store::note_file`] checks it.
    pub fn run_text(&self, id: &NoteId, name: &str, max: u64) -> Result<Option<String>> {
        let name = format!("run/{name}");
        if !self.dir().join(id.as_str()).join(&name).exists() {
            return Ok(None);
        }
        let path = self.note_file(id, &name)?;
        let mut bytes = Vec::new();
        std::fs::File::open(&path)
            .and_then(|f| f.take(max).read_to_end(&mut bytes))
            .map_err(|e| NoteError::Io(path.clone(), e))?;
        Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
    }
}

/// `path` without the `\\?\` prefix `canonicalize` gives it (`\\?\UNC\` as `\\`).
fn plain_path(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path
    }
}

/// `before-<n>.png` as `(false, n)`, `after-<n>.png` as `(true, n)`.
fn picture_number(name: &str) -> Option<(bool, u32)> {
    let stem = name.strip_suffix(".png")?;
    let (after, n) = if let Some(n) = stem.strip_prefix("before-") {
        (false, n)
    } else {
        (true, stem.strip_prefix("after-")?)
    };
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((after, n.parse().ok()?))
}

/// A running note's progress (QA-096): the last `last` lines of its `run/log.jsonl` in words,
/// oldest first, each substituted by `scrub` (the log holds the model's output) and cut to
/// [`WORDS_MAX_CHARS`]. Empty when the note has no log yet.
///
/// The model's tools read "Read apps/…", "Edited apps/…" and "Searched for …"; its end
/// "Finished: …" (or "Stopped: …" for an error); a rejected plan limit "Waiting: …"; the runner's
/// own lines read as they are written. A line of any other kind is passed over.
pub fn run_log_words(store: &Store, id: &NoteId, last: usize, scrub: &Scrubber) -> Vec<String> {
    let Ok(path) = store.note_file(id, "run/log.jsonl") else {
        return Vec::new();
    };
    let Some(text) = tail(&path) else {
        return Vec::new();
    };
    let words: Vec<String> = text
        .lines()
        .flat_map(line_words)
        .map(|w| cap(&one_line(&scrub.text(&w))))
        .collect();
    words[words.len().saturating_sub(last)..].to_vec()
}

/// The log's last [`LOG_TAIL_BYTES`], its first line dropped when it was cut. The runner writes
/// the log with read, write and delete sharing, as `File::open` opens it, so neither waits.
fn tail(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(LOG_TAIL_BYTES);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if start > 0 {
        return Some(
            text.split_once('\n')
                .map_or(String::new(), |(_, rest)| rest.to_string()),
        );
    }
    Some(text)
}

/// One line of the log in words: none, one, or one per tool the model used in it.
fn line_words(line: &str) -> Vec<String> {
    let Ok(event) = serde_json::from_str::<Value>(line) else {
        return Vec::new();
    };
    match event["type"].as_str() {
        Some("assistant") => event["message"]["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c["type"] == "tool_use")
            .filter_map(|c| tool_words(c["name"].as_str()?, &c["input"]))
            .collect(),
        Some("result") => {
            let words = if event["is_error"] == true {
                text(&event["result"]).map(|r| format!("Stopped: {r}"))
            } else {
                Some(
                    text(&event["structured_output"]["summary"])
                        .map_or_else(|| "Finished.".to_string(), |s| format!("Finished: {s}")),
                )
            };
            words.into_iter().collect()
        }
        Some("rate_limit_event") if event["rate_limit_info"]["status"] == "rejected" => {
            vec!["Waiting: the plan limit was reached.".to_string()]
        }
        Some(NOTE_RESTORED | "lil_text") => text(&event["text"])
            .map(str::to_string)
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

/// `v`'s text, trimmed; `None` for none or only spaces.
fn text(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// A tool use in words; `None` for a tool the panel doesn't name.
fn tool_words(name: &str, input: &Value) -> Option<String> {
    let path = |key: &str| input[key].as_str().map(shown_path);
    match name {
        "Read" => Some(format!("Read {}", path("file_path")?)),
        "Edit" | "Write" | "MultiEdit" => Some(format!("Edited {}", path("file_path")?)),
        "NotebookEdit" => Some(format!("Edited {}", path("notebook_path")?)),
        "Grep" | "Glob" => Some(format!("Searched for {}", input["pattern"].as_str()?)),
        _ => None,
    }
}

/// A path the model named, as the panel shows it: from the runner worktree's root when it is in
/// the worktree, as it is when relative, else its file name only, so no local path is shown.
fn shown_path(raw: &str) -> String {
    let path = raw.replace('\\', "/");
    let marker = format!("/{RUNNER_WORKTREE}/");
    if let Some(at) = path.to_ascii_lowercase().find(&marker) {
        return path[at + marker.len()..].to_string();
    }
    let absolute = path.starts_with('/') || path.as_bytes().get(1) == Some(&b':');
    if !absolute {
        return path.trim_start_matches("./").to_string();
    }
    path.rsplit('/').next().unwrap_or_default().to_string()
}

/// `s` with each control character (a line break, a tab) and each bidi control (an override,
/// an isolate, a mark) as a space: one line of words, drawn in the order it is written.
fn one_line(s: &str) -> String {
    let bidi = |c: char| {
        matches!(
            c,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
    };
    s.chars()
        .map(|c| if c.is_control() || bidi(c) { ' ' } else { c })
        .collect()
}

/// `s` cut to [`WORDS_MAX_CHARS`] characters, ending in "…" when cut.
fn cap(s: &str) -> String {
    if s.chars().count() <= WORDS_MAX_CHARS {
        return s.to_string();
    }
    let mut cut: String = s.chars().take(WORDS_MAX_CHARS - 1).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::note::sample;
    use crate::{Kind, Size, Terms};

    fn store() -> (tempfile::TempDir, Store, NoteId) {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(tmp.path().join("dev-notes"));
        let note = sample(Kind::Change, Size::Small);
        store.save_draft(&note).unwrap();
        (tmp, store, note.id)
    }

    fn scrubber() -> Scrubber {
        let terms = Terms {
            labels: Vec::new(),
            profile_dir: Some(r"C:\Users\Fake".to_string()),
            machine: Some("PC-SAMPLE".to_string()),
            machine_names: Vec::new(),
            names: Vec::new(),
        };
        Scrubber::new(&terms, None)
    }

    #[test] // spec: QA-096
    fn a_path_outside_the_note_folder_is_refused() {
        let (tmp, store, id) = store();
        let folder = store.dir().join(id.as_str());
        std::fs::create_dir_all(folder.join("run")).unwrap();
        std::fs::write(folder.join("pick-1.png"), b"png").unwrap();
        std::fs::write(folder.join("run").join("after-1.png"), b"png").unwrap();
        // A file beside the store and one in another note's folder.
        std::fs::write(tmp.path().join("secret.png"), b"png").unwrap();
        let other = sample(Kind::Idea, Size::Big);
        store.save_draft(&other).unwrap();

        let resolved = |p: PathBuf| plain_path(p.canonicalize().unwrap());
        assert_eq!(
            store.note_file(&id, "pick-1.png").unwrap(),
            resolved(folder.join("pick-1.png"))
        );
        assert_eq!(
            store.note_file(&id, "run/after-1.png").unwrap(),
            resolved(folder.join("run/after-1.png"))
        );
        assert!(
            !store
                .note_file(&id, "pick-1.png")
                .unwrap()
                .starts_with(r"\\?\")
        );
        let secret = tmp.path().join("secret.png");
        let secret = secret.to_string_lossy();
        let other_note = format!("../{}/note.json", other.id);
        for name in [
            "../../secret.png",
            "..\\..\\secret.png",
            "run/../../../secret.png",
            other_note.as_str(),
            secret.as_ref(),
            "C:secret.png",
            "/secret.png",
            "run",
            "run/sub/after-1.png",
            "missing.png",
            "",
        ] {
            let err = store.note_file(&id, name).unwrap_err();
            assert!(matches!(err, NoteError::Outside { .. }), "{name:?}: {err}");
            assert!(err.to_string().contains("isn't a file of note"), "{err}");
        }
        // A file link in the folder that leads out of it is refused too. Making one needs a
        // privilege this PC may not hold: then the case is skipped, and says so.
        let link = folder.join("run").join("before-1.png");
        match std::os::windows::fs::symlink_file(tmp.path().join("secret.png"), &link) {
            Ok(()) => assert!(store.note_file(&id, "run/before-1.png").is_err()),
            Err(e) => eprintln!("skipped: the file-link case (no link made: {e})"),
        }
        // A note that doesn't exist has no files.
        let gone = NoteId::parse("dn_000000000000").unwrap();
        assert!(matches!(
            store.note_file(&gone, "note.json"),
            Err(NoteError::NotFound(_))
        ));
    }

    /// A junction from `link` to the folder `target` (no privilege needed, unlike a link).
    fn junction(link: &Path, target: &Path) {
        let made = std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(made.status.success(), "mklink /J: {made:?}");
    }

    #[test] // spec: QA-096
    fn a_run_folder_that_is_a_junction_out_is_refused() {
        let (tmp, store, id) = store();
        let folder = store.dir().join(id.as_str());
        // `run/` leads out of the note's folder, to a folder holding a run's files.
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("after-1.png"), b"png").unwrap();
        std::fs::write(outside.join("report.json"), b"{}").unwrap();
        junction(&folder.join("run"), &outside);
        assert!(folder.join("run").join("after-1.png").is_file());

        let err = store.note_file(&id, "run/after-1.png").unwrap_err();
        assert!(matches!(err, NoteError::Outside { .. }), "{err}");
        assert!(matches!(
            store.run_text(&id, "report.json", 1024),
            Err(NoteError::Outside { .. })
        ));
        assert_eq!(store.run_pictures(&id).unwrap(), Vec::new());
    }

    #[test] // spec: QA-096
    fn a_note_folder_that_is_a_junction_out_is_refused() {
        let (tmp, store, _) = store();
        // The note's folder itself leads out of the store.
        let outside = tmp.path().join("elsewhere");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.png"), b"png").unwrap();
        let id = NoteId::parse("dn_00000000000b").unwrap();
        junction(&store.dir().join(id.as_str()), &outside);
        assert!(store.dir().join(id.as_str()).join("secret.png").is_file());
        let err = store.note_file(&id, "secret.png").unwrap_err();
        assert!(matches!(err, NoteError::Outside { .. }), "{err}");
    }

    #[test] // spec: QA-096
    fn run_pictures_pair_before_and_after_by_number() {
        let (_tmp, store, id) = store();
        assert_eq!(store.run_pictures(&id).unwrap(), Vec::new());
        let run = store.dir().join(id.as_str()).join("run");
        std::fs::create_dir_all(&run).unwrap();
        for name in [
            "after-2.png",
            "before-1.png",
            "after-1.png",
            "before-x.png",
            "log.jsonl",
            "after-10.png",
        ] {
            std::fs::write(run.join(name), b"png").unwrap();
        }
        let got = store.run_pictures(&id).unwrap();
        assert_eq!(
            got,
            vec![
                RunPicture {
                    n: 1,
                    before: Some(run.join("before-1.png")),
                    after: Some(run.join("after-1.png"))
                },
                RunPicture {
                    n: 2,
                    before: None,
                    after: Some(run.join("after-2.png"))
                },
                RunPicture {
                    n: 10,
                    before: None,
                    after: Some(run.join("after-10.png"))
                },
            ]
        );
        assert_eq!(store.run_text(&id, "report.json", 1024).unwrap(), None);
        std::fs::write(run.join("report.json"), br#"{"schema": 1}"#).unwrap();
        assert_eq!(
            store.run_text(&id, "report.json", 1024).unwrap().as_deref(),
            Some(r#"{"schema": 1}"#)
        );
        assert_eq!(
            store.run_text(&id, "report.json", 4).unwrap().as_deref(),
            Some(r#"{"sc"#)
        );
        assert!(store.run_text(&id, "../note.json", 1024).is_err());
    }

    #[test] // spec: QA-096
    fn log_words_keep_to_one_line_in_reading_order() {
        let (_tmp, store, id) = store();
        let run = store.dir().join(id.as_str()).join("run");
        std::fs::create_dir_all(&run).unwrap();
        let line = r#"{"type":"lil_text","text":"two\nlines\r\tand\u202ereversed\u2066isolated\u2069 <b>bold</b>"}"#;
        std::fs::write(run.join("log.jsonl"), format!("{line}\n")).unwrap();
        assert_eq!(
            run_log_words(&store, &id, 5, &scrubber()),
            ["two lines  and reversed isolated  <b>bold</b>"]
        );
    }

    #[test] // spec: QA-096
    fn log_lines_map_to_words_and_are_scrubbed() {
        let (_tmp, store, id) = store();
        let run = store.dir().join(id.as_str()).join("run");
        std::fs::create_dir_all(&run).unwrap();
        let worktree = r"C:\\Users\\Fake\\src\\lilith-notes-runner";
        let long = "x".repeat(400);
        let lines = [
            r#"{"type":"system","subtype":"init","cwd":"C:\\Users\\Fake"}"#.to_string(),
            format!(
                r#"{{"type":"assistant","message":{{"content":[{{"type":"text","text":"Looking"}},{{"type":"tool_use","name":"Read","input":{{"file_path":"{worktree}\\apps\\lil-ui-kit\\qml\\shell\\TopBar.qml"}}}}]}}}}"#
            ),
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Grep","input":{"pattern":"pointButton","path":"apps"}},{"type":"tool_use","name":"Glob","input":{"pattern":"apps/**/*.qml"}}]}}"#.to_string(),
            format!(
                r#"{{"type":"assistant","message":{{"content":[{{"type":"tool_use","name":"Edit","input":{{"file_path":"{worktree}/apps/lil-ui-kit/qml/shell/TopBar.qml","old_string":"a","new_string":"b"}}}}]}}}}"#
            ),
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Write","input":{"file_path":"D:\\elsewhere\\notes.txt"}}]}}"#.to_string(),
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"ls"}}]}}"#.to_string(),
            r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"C:\\Users\\Fake\\secret"}]}}"#.to_string(),
            "not json at all".to_string(),
            r#"{"type":"lil_text","text":"claude printed C:\\Users\\Fake\\.claude on PC-SAMPLE"}"#.to_string(),
            r#"{"type":"notes.note_restored","id":"dn_0123456789ab","text":"note dn_0123456789ab was put back as it was when this run started: a move made during the run has to be made again"}"#.to_string(),
            r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed"}}"#.to_string(),
            r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1800003600}}"#.to_string(),
            format!(r#"{{"type":"lil_text","text":"{long}"}}"#),
            r#"{"type":"result","structured_output":{"outcome":"changed","summary":"Made the button say Keep.","suites":["tst_top_bar"]}}"#.to_string(),
        ];
        std::fs::write(run.join("log.jsonl"), lines.join("\n") + "\n").unwrap();
        let words = run_log_words(&store, &id, 50, &scrubber());
        assert_eq!(
            words[..8],
            [
                "Read apps/lil-ui-kit/qml/shell/TopBar.qml",
                "Searched for pointButton",
                "Searched for apps/**/*.qml",
                "Edited apps/lil-ui-kit/qml/shell/TopBar.qml",
                "Edited notes.txt",
                r"claude printed %USERPROFILE%\.claude on <machine>",
                "note dn_0123456789ab was put back as it was when this run started: a move made \
                 during the run has to be made again",
                "Waiting: the plan limit was reached.",
            ]
        );
        assert_eq!(words[8].chars().count(), WORDS_MAX_CHARS);
        assert!(words[8].ends_with('…'));
        assert_eq!(words[9], "Finished: Made the button say Keep.");
        assert_eq!(words.len(), 10);
        // No local path or name is left.
        for w in &words {
            assert!(!w.contains("Fake") && !w.contains("PC-SAMPLE"), "{w}");
        }
        // The last lines only.
        assert_eq!(
            run_log_words(&store, &id, 2, &scrubber()),
            words[8..].to_vec()
        );
        // No log yet: nothing.
        let other = sample(Kind::Change, Size::Small);
        store.save_draft(&other).unwrap();
        assert!(run_log_words(&store, &other.id, 5, &scrubber()).is_empty());
    }
}
