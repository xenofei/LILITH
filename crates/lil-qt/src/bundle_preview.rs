//! The diagnostics bundle's redaction preview, its Qt-free part (QA-121; PDF-R17; Appendix M
//! "Bundles and the redaction preview"), served to QML by the bridge's `BundleReader`:
//! - [`file_lines`]: a preview file's text as the panel shows it, every line of it, whole. A
//!   character a reader couldn't see (a control but the tab, a bidirectional or zero-width
//!   character) is shown as `⟨U+XXXX⟩`, so nothing in the file is hidden; each span the core
//!   marked as replaced in the preview's `index.json` (UTF-8 bytes of the file) is given in
//!   UTF-16 units of its line as shown, as QML counts; and a line the full form's copy holds
//!   otherwise is flagged.
//! - [`search`]: the search box's match, a literal one ignoring case, over every file of the
//!   form the preview is made for: the shareable form's `files` folder, or for the full form each
//!   file's hidden full copy where there is one, and `job_full.json`.
//!
//! The text searched for never leaves the app process: it is never logged, stored or sent, and
//! nothing in this module logs.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The most hits [`search`] gives; it counts the rest.
pub const MAX_HITS: usize = 1000;

/// The preview's hidden folder of the full form's copies, beside its `files` folder.
const FULL_DIR: &str = "full";
/// The full form's own file.
const JOB_FULL: &str = "job_full.json";
/// The preview's list of its files with each one's marks, beside its `files` folder.
const INDEX: &str = "index.json";

/// What is read of [`INDEX`].
#[derive(Deserialize)]
struct Index {
    files: Vec<IndexFile>,
}

#[derive(Deserialize)]
struct IndexFile {
    name: String,
    /// Left out when the file has none.
    #[serde(default)]
    marks: Vec<Mark>,
}

/// A replaced span as the core writes it: `start` and `len` in UTF-8 bytes of the file.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Mark {
    pub kind: String,
    pub start: u64,
    pub len: u64,
}

/// A replaced span of a shown line, in UTF-16 units of its text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LineMark {
    pub start: usize,
    pub len: usize,
    pub kind: String,
}

/// One line of a file as shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    pub text: String,
    pub marks: Vec<LineMark>,
    /// The full form's copy holds this line otherwise.
    pub differs: bool,
}

/// One line [`search`] found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hit {
    pub file: String,
    /// Its number, from 1.
    pub line: usize,
    /// The line as shown.
    pub text: String,
}

/// What [`search`] found: at most [`MAX_HITS`] hits, in the files' order, and how many more.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Found {
    pub hits: Vec<Hit>,
    pub more: usize,
}

/// `name` (a preview file's name, `/` between folders) under `dir`, when it is a plain relative
/// name: no root, drive, `\`, `:`, and no empty, `.` or `..` part.
fn under(dir: &Path, name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains(['\\', ':']) {
        return None;
    }
    let mut path = dir.to_path_buf();
    for part in name.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return None;
        }
        path.push(part);
    }
    Some(path)
}

/// The hidden full copy of `name` for the preview whose `files` folder is `dir`, when there is
/// one.
fn full_copy(dir: &Path, name: &str) -> Option<PathBuf> {
    under(&dir.parent()?.join(FULL_DIR), name).filter(|p| p.is_file())
}

/// Whether `c` is a character a reader couldn't see: a control but the tab, a bidirectional
/// control, or another invisible character ([`lil_parse::is_invisible`]).
fn unseen(c: char) -> bool {
    (c.is_control() && c != '\t')
        || matches!(
            c,
            '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
        || lil_parse::is_invisible(c)
}

/// `line` as shown, and where each byte of it is in the text shown, in UTF-16 units: one entry
/// per character's start, and one for the end.
fn shown(line: &str) -> (String, Vec<(usize, usize)>) {
    let mut text = String::with_capacity(line.len());
    let mut at = Vec::with_capacity(line.len() + 1);
    let mut units = 0;
    for (i, c) in line.char_indices() {
        at.push((i, units));
        if unseen(c) {
            let marker = format!("\u{27e8}U+{:04X}\u{27e9}", u32::from(c));
            units += marker.encode_utf16().count();
            text.push_str(&marker);
        } else {
            units += c.len_utf16();
            text.push(c);
        }
    }
    at.push((line.len(), units));
    (text, at)
}

/// The UTF-16 position of byte `b` of a line by its table from [`shown`]: the character that
/// holds it.
fn unit_at(at: &[(usize, usize)], b: usize) -> usize {
    match at.binary_search_by_key(&b, |(byte, _)| *byte) {
        Ok(k) => at[k].1,
        Err(k) => at[k.saturating_sub(1)].1,
    }
}

/// `text` cut into its lines: at each `\n`, a `\r` before it part of the line break; with each
/// line's start, in bytes. A last line break starts no line.
fn lines(text: &str) -> Vec<(usize, &str)> {
    let mut found = Vec::new();
    let mut start = 0;
    for piece in text.split_inclusive('\n') {
        let body = piece.strip_suffix('\n').unwrap_or(piece);
        let body = body.strip_suffix('\r').unwrap_or(body);
        found.push((start, body));
        start += piece.len();
    }
    found
}

/// `text` (a preview file's) as the panel shows it, line by line ([`file_lines`]), with
/// `marks` (UTF-8 bytes of `text`) on their lines, and each line flagged that `full` (the full
/// form's copy, if it has one) holds otherwise.
pub fn shown_lines(text: &str, full: Option<&str>, marks: &[Mark]) -> Vec<Line> {
    let full_lines: Option<Vec<&str>> =
        full.map(|f| lines(f).into_iter().map(|(_, l)| l).collect());
    let mut marks: Vec<&Mark> = marks.iter().filter(|m| m.len > 0).collect();
    marks.sort_by_key(|m| m.start);
    let mut next = 0;
    let mut shown_lines = Vec::new();
    for (k, (start, body)) in lines(text).into_iter().enumerate() {
        let end = start + body.len();
        let (line_text, at) = shown(body);
        let mut line_marks = Vec::new();
        // Each mark that reaches into this line, clipped to it.
        while next < marks.len() && (marks[next].start + marks[next].len) as usize <= start {
            next += 1;
        }
        for m in &marks[next..] {
            let (m_start, m_end) = (m.start as usize, (m.start + m.len) as usize);
            if m_start >= end.max(start + 1) {
                break;
            }
            let (from, to) = (m_start.max(start) - start, m_end.min(end) - start);
            if to <= from || !body.is_char_boundary(from) || !body.is_char_boundary(to) {
                continue;
            }
            let (u_from, u_to) = (unit_at(&at, from), unit_at(&at, to));
            line_marks.push(LineMark {
                start: u_from,
                len: u_to - u_from,
                kind: m.kind.clone(),
            });
        }
        let differs = full_lines
            .as_ref()
            .is_some_and(|f| f.get(k).copied() != Some(body));
        shown_lines.push(Line {
            text: line_text,
            marks: line_marks,
            differs,
        });
    }
    shown_lines
}

/// The marks of file `name` of the preview whose `files` folder is `dir`, from its [`INDEX`].
fn marks_of(dir: &Path, name: &str) -> std::io::Result<Vec<Mark>> {
    let index = std::fs::read(dir.with_file_name(INDEX))?;
    let index: Index = serde_json::from_slice(&index)?;
    index
        .files
        .into_iter()
        .find(|f| f.name == name)
        .map(|f| f.marks)
        .ok_or_else(|| std::io::Error::other("the preview's index doesn't list it"))
}

/// File `name` of the preview whose `files` folder is `dir`, as the panel shows it
/// ([`shown_lines`]), with its marks and the lines its full copy holds otherwise.
///
/// # Errors
/// When `name` isn't a preview file's name, or the file or its marks can't be read: a file is
/// never shown as if nothing was removed from it.
pub fn file_lines(dir: &Path, name: &str) -> std::io::Result<Vec<Line>> {
    let path = under(dir, name).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a file of the preview",
        )
    })?;
    let text = String::from_utf8_lossy(&std::fs::read(path)?).into_owned();
    let marks = marks_of(dir, name)?;
    let full = full_copy(dir, name)
        .and_then(|p| std::fs::read(p).ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned());
    Ok(shown_lines(&text, full.as_deref(), &marks))
}

/// Every line of the preview's files that holds `needle`, ignoring case (a literal match, no
/// pattern): `names` are the preview's files (its answer's, in order) in the `files` folder
/// `dir`. For the full form (`full_form`), each file's hidden full copy is searched where it
/// has one, and `job_full.json` too. A file that can't be read is passed over. An empty needle
/// finds nothing. Nothing is logged (module docs).
pub fn search(dir: &Path, names: &[String], full_form: bool, needle: &str) -> Found {
    let mut found = Found::default();
    let needle = needle.to_lowercase();
    if needle.is_empty() {
        return found;
    }
    let mut files: Vec<(&str, Option<PathBuf>)> = names
        .iter()
        .map(|name| {
            let full = full_form.then(|| full_copy(dir, name)).flatten();
            (name.as_str(), full.or_else(|| under(dir, name)))
        })
        .collect();
    if full_form && !names.iter().any(|n| n == JOB_FULL) {
        files.push((JOB_FULL, full_copy(dir, JOB_FULL)));
    }
    for (name, path) in files {
        let Some(bytes) = path.and_then(|p| std::fs::read(p).ok()) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        for (k, (_, line)) in lines(&text).into_iter().enumerate() {
            if !line.to_lowercase().contains(&needle) {
                continue;
            }
            if found.hits.len() == MAX_HITS {
                found.more += 1;
                continue;
            }
            found.hits.push(Hit {
                file: name.to_string(),
                line: k + 1,
                text: shown(line).0,
            });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(kind: &str, start: usize, len: usize) -> Mark {
        Mark {
            kind: kind.to_string(),
            start: start as u64,
            len: len as u64,
        }
    }

    /// A preview with `files` shown and `full` copies hidden, as the core writes it.
    fn preview(files: &[(&str, &str)], full: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("bp_0123456789abcdef");
        for (folder, list) in [("files", files), (FULL_DIR, full)] {
            for (name, text) in list {
                let path = under(&dir.join(folder), name).unwrap();
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, text).unwrap();
            }
        }
        (root, dir.join("files"))
    }

    /// QA-121: the marks land on their spans in UTF-16 units of the line shown, after text of
    /// more than one byte and a character shown as a marker; a mark over a line break is on
    /// both lines; the lines the full copy holds otherwise are flagged; nothing is cut.
    #[test] // spec: QA-121
    fn marks_and_differing_lines_are_placed_on_the_lines_shown() {
        let text = "é <path> x\r\n\u{202e}<redacted>\nmodel 1.gguf\n";
        let full = "é <path> x\nnot this\nSample.gguf\n";
        let marks = [
            mark("path", 3, 6),
            mark("key", 16, 10),
            mark("model", 27, 12),
            mark("user", 0, 0),
        ];
        let shown = shown_lines(text, Some(full), &marks);
        assert_eq!(shown.len(), 3, "{shown:?}");
        assert_eq!(shown[0].text, "é <path> x");
        assert_eq!(
            shown[0].marks,
            [LineMark {
                start: 2,
                len: 6,
                kind: "path".into()
            }]
        );
        assert!(!shown[0].differs);
        assert_eq!(shown[1].text, "\u{27e8}U+202E\u{27e9}<redacted>");
        let m = &shown[1].marks[0];
        let units: Vec<u16> = shown[1].text.encode_utf16().collect();
        assert_eq!(
            String::from_utf16(&units[m.start..m.start + m.len]).unwrap(),
            "<redacted>"
        );
        assert!(shown[1].differs && shown[2].differs);
        assert_eq!(shown[2].marks[0].kind, "model");
        assert_eq!(shown[2].marks[0].len, "model 1.gguf".len());
        // A long line is shown whole.
        let long = "a".repeat(100_000);
        assert_eq!(shown_lines(&long, None, &[])[0].text.len(), 100_000);
    }

    /// QA-121: a file opens with the marks the preview's index holds for it; without an index
    /// that reads and lists it, it is an error and never a file with nothing removed.
    #[test] // spec: QA-121
    fn a_file_opens_with_its_marks_or_not_at_all() {
        let (_root, dir) = preview(&[("a.json", "é <path>\n"), ("b.json", "none\n")], &[]);
        let index = dir.with_file_name(INDEX);
        assert!(file_lines(&dir, "a.json").is_err(), "no index");
        std::fs::write(
            &index,
            r#"{"created":1,"files":[{"name":"a.json","redactions":1,
                "marks":[{"kind":"path","start":3,"len":6}]},{"name":"b.json","redactions":0}]}"#,
        )
        .unwrap();
        let marks = file_lines(&dir, "a.json").unwrap().remove(0).marks;
        assert_eq!((marks[0].start, marks[0].len), (2, 6));
        assert!(file_lines(&dir, "b.json").unwrap()[0].marks.is_empty());
        std::fs::write(&index, r#"{"created":1,"files":[]}"#).unwrap();
        assert!(file_lines(&dir, "a.json").is_err(), "not listed");
        std::fs::write(&index, "{").unwrap();
        assert!(file_lines(&dir, "a.json").is_err(), "a cut index");
    }

    /// QA-121: the search finds the text in every file of the form, ignoring case: a shown
    /// file, a log in its folder, and for the full form the hidden full copy and
    /// `job_full.json`; never a name that leaves the preview's folders.
    #[test] // spec: QA-121
    fn search_finds_text_in_every_file() {
        let (_root, dir) = preview(
            &[
                ("health.json", "{\"x\": \"Sample Title here\"}\n"),
                ("engines.json", "custom node 1\n"),
                (
                    "logs/lil-core.2027-01-15.log",
                    "one\nthe sample title again\n",
                ),
            ],
            &[
                ("engines.json", "Sample Title nodes\n"),
                (JOB_FULL, "{\"arguments\": \"SAMPLE TITLE\"}\n"),
            ],
        );
        std::fs::write(
            dir.parent().unwrap().parent().unwrap().join("outside.txt"),
            "Sample Title",
        )
        .unwrap();
        let names: Vec<String> = [
            "health.json",
            "engines.json",
            "logs/lil-core.2027-01-15.log",
            "../../outside.txt",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let shareable = search(&dir, &names, false, "sample title");
        let at: Vec<(&str, usize)> = shareable
            .hits
            .iter()
            .map(|h| (h.file.as_str(), h.line))
            .collect();
        assert_eq!(
            at,
            [("health.json", 1), ("logs/lil-core.2027-01-15.log", 2)]
        );
        assert_eq!(shareable.hits[1].text, "the sample title again");
        let full = search(&dir, &names, true, "Sample Title");
        let at: Vec<(&str, usize)> = full
            .hits
            .iter()
            .map(|h| (h.file.as_str(), h.line))
            .collect();
        assert_eq!(
            at,
            [
                ("health.json", 1),
                ("engines.json", 1),
                ("logs/lil-core.2027-01-15.log", 2),
                (JOB_FULL, 1)
            ]
        );
        assert_eq!(search(&dir, &names, true, ""), Found::default());
        // Past the cap, the rest are counted.
        let many = "x\n".repeat(MAX_HITS + 5);
        let (_root, dir) = preview(&[("a.log", &many)], &[]);
        let found = search(&dir, &["a.log".to_string()], false, "X");
        assert_eq!((found.hits.len(), found.more), (MAX_HITS, 5));
    }

    /// A tracing subscriber that keeps everything every event and span says, at every level.
    #[derive(Default, Clone)]
    struct Everything(std::sync::Arc<std::sync::Mutex<String>>);

    impl tracing::field::Visit for Everything {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            self.0
                .lock()
                .unwrap()
                .push_str(&format!("{}={value:?}\n", field.name()));
        }
    }

    impl tracing::Subscriber for Everything {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            self.0.lock().unwrap().push_str(span.metadata().name());
            span.record(&mut self.clone());
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, values: &tracing::span::Record<'_>) {
            values.record(&mut self.clone());
        }
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            event.record(&mut self.clone());
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    /// QA-121: what you type in the search box reaches no log. The app's own log (the
    /// process's subscriber, as `init_logs` starts it) and a subscriber that keeps every event
    /// and span at every level both hold nothing of a search, a hit, a miss or a file opened
    /// with it, run on this thread and on a thread of its own as the bridge runs it; a line
    /// logged around them is there, so the capture works. The app's log is the process's one
    /// subscriber, so the test runs in a process of its own.
    #[test] // spec: QA-121
    fn search_text_is_never_logged() {
        const OWN_PROCESS: &str = "LIL_QT_SEARCH_LOG_TEST";
        const TYPED: &str = "Sample Secret Title";
        if std::env::var_os(OWN_PROCESS).is_none() {
            let name = "bundle_preview::tests::search_text_is_never_logged";
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", name, "--nocapture", "--test-threads=1"])
                .env(OWN_PROCESS, "1")
                .output()
                .unwrap();
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(
                out.status.success() && text.contains("test result: ok. 1 passed"),
                "in a process of its own:\n{text}"
            );
            assert!(!text.contains(TYPED), "the test's own output:\n{text}");
            return;
        }
        let logs = tempfile::tempdir().unwrap();
        let _guard = lil_platform::logs::init_at(logs.path(), "lil-image", 1 << 20).unwrap();
        let (_root, dir) = preview(
            &[("errors.json", "{\"m\": \"sample secret title\"}\n")],
            &[(JOB_FULL, "Sample Secret Title\n")],
        );
        let names = vec!["errors.json".to_string(), "../x".to_string()];
        let everything = Everything::default();
        tracing::info!("before the search");
        tracing::subscriber::with_default(everything.clone(), || {
            tracing::info!("the capture works");
            for full in [false, true] {
                assert!(!search(&dir, &names, full, TYPED).hits.is_empty());
                assert!(
                    search(&dir, &names, full, &format!("{TYPED} nowhere"))
                        .hits
                        .is_empty()
                );
            }
            let _ = file_lines(&dir, "errors.json");
            let _ = file_lines(&dir, TYPED);
        });
        let worker = {
            let dir = dir.clone();
            std::thread::spawn(move || search(&dir, &names, true, TYPED).hits.len())
        };
        assert_eq!(worker.join().unwrap(), 2);
        tracing::info!("after the search");
        let captured = everything.0.lock().unwrap().clone();
        assert!(captured.contains("the capture works"), "{captured}");
        let mut app_log = String::new();
        for entry in std::fs::read_dir(logs.path()).unwrap() {
            app_log.push_str(&std::fs::read_to_string(entry.unwrap().path()).unwrap());
        }
        assert!(app_log.contains("after the search"), "{app_log}");
        for (what, text) in [("every event", &captured), ("the app's log", &app_log)] {
            assert!(
                !text.to_lowercase().contains(&TYPED.to_lowercase()),
                "{what} holds the search:\n{text}"
            );
        }
    }
}
