//! A finding's place (QA-113; PDF-R7; Appendix M "Places and finding ids"):
//! `<component>:<subject>`, such as `engine:comfyui`, `volume:<volume GUID>`,
//! `workspace:<workspace id>`, `process:lil-image`, `qml:<file>:<line> (<category>)`, `qt:<category>`,
//! `check:<check id>`, `cap:<cap>` (`cap:monthly`, `cap:provider:<id>`),
//! `hardware:<alert id>` (`hardware:gpu_spill`) or `file:<file name>` (`file:suite.toml`);
//! QA-098's alerts are per cap and per alert id, and a finding about one file the core reads
//! (`store.file_unusable`) is per file name. A background `core.bug`'s place also names the
//! operation that met the fault ([`Place::met_by`]): `process:lil-core:confirm.notify_reachable`,
//! `workspace:<workspace id>:index.actor`.
//!
//! A place is built only by [`Place::new`] from typed parts, so the same problem has the same
//! place, and so the same finding, every time (one problem never splits into many findings):
//! - **Paths.** A subject with a `\` or `/` is a path. A relative one (a repo-relative source
//!   path, as Appendix K makes them) keeps its segments, with `/`. An absolute one (a drive, a
//!   root, a share, a URL, `~`, `%…%`, or any `..`), and one with a `Users` segment (a profile
//!   path without its drive), keeps its last segment alone, and that only when it is a file
//!   name the shared list keeps ([`lil_platform::path_text::kept_file_name`]: `.qml`, `.json`,
//!   `.toml` and the like); any other, a folder among them, is `<path>`
//!   (`process:D:\Clients\Sample` is `process:<path>`). So a place never holds a path under
//!   the user profile, nor a project's folder or title, from an absolute path. A file's subject
//!   is the exception (below).
//! - **Ids and temporary names.** A GUID is dropped whole. The rest is read as words: runs of
//!   letters, digits and `_` between other characters. A word that is a temporary name (`tmp`
//!   then digits, or hex digits alone: `tmpa8x9k2`, `tmp_4f2a`, `tmpA1B2`; not `tmpl_loader`)
//!   is dropped. A word's runs of letters and digits between its `_`s are read next: a run of
//!   [`ID_CHARS`] + 2 or more hex digits (a job id, a hash, a long number) is dropped.
//! - **A file's subject** (`file:`) is its exact file name alone, whatever path it is given
//!   with, absolute or not: nothing in it is dropped or changed (no number, id, GUID or
//!   temporary name), so different files are never one finding. The
//!   live store and panel keep it; the shareable bundle numbers it (`file:inbox file 1.png`,
//!   [`crate::diagnostics::bundle`]), and the full form keeps it.
//! - **A QML warning's file** (`qml:`) is kept exactly too: a name alone
//!   or a relative path as it is (`Page2.qml` stays `Page2.qml`); an absolute path keeps its
//!   last segment as it is when the shared list keeps that name, else is `<path>`, as above. The
//!   Qt category the app puts after it ([`qml_category`]) is read as a `qt:` place's is, so two
//!   categories at one line are two places; a subject without one is a place too.
//!   The rules below are for every other subject.
//! - **The numbers in paths.** In a path a run with a digit is dropped too when it is all
//!   digits or at least [`ID_CHARS`] long (a timestamp, a counter), and otherwise loses its
//!   digits (`logs/run2.11.log` is `logs/run.log`). Any other subject (an engine id, a process
//!   name, a check id, a Qt category, a cap, which names a provider by its id and nothing
//!   personal, a Hardware alert id) keeps its numbers: `llama3`, `python3.11` and `h264` stay
//!   as they are.
//! - A run of other characters keeps its first; none is left at either end.
//! - **The subject that is an id.** A volume's subject is its GUID (lower case), and a
//!   workspace's its id (16 lower-case hex digits): they are the place itself, and stay. So does
//!   the destination id that ends a backup drive's check (`check:backup.drive.<destination id>`),
//!   so two drives are two findings. A QML warning's `:<line>` stays.
//! - At most [`MAX_SUBJECT_CHARS`] characters are kept; a subject that comes out empty is `-`.
//!   A longer file or QML file name keeps its extension and loses the end of its stem:
//!   `<first characters of the stem>.png`.

use std::fmt;

use lil_platform::path_text::{PATH, kept_file_name};

use crate::backup::secret::is_destination_id;

/// A place's component (Appendix M). `events` defines it, so that the reporting route every
/// module uses names no type of this module.
pub use crate::events::PlaceComponent as Component;

/// The longest subject kept, in characters.
pub const MAX_SUBJECT_CHARS: usize = 200;
/// A run of letters and digits with a digit, this long or longer, is an id (module docs).
pub const ID_CHARS: usize = 6;

/// A finding's place (module docs).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Place(String);

impl Place {
    /// The place of `subject` under `component` (module docs).
    pub fn new(component: Component, subject: &str) -> Place {
        let subject = subject.trim();
        let subject = match component {
            Component::Workspace if is_workspace_id(subject) => subject.to_string(),
            Component::Check if is_drive_check(subject) => subject.to_string(),
            Component::Volume => volume_guid(subject).unwrap_or_else(|| clean(subject)),
            Component::Qml => qml(subject),
            Component::File => exact_file_name(subject),
            _ => clean(subject),
        };
        let subject = if subject.is_empty() {
            "-".to_string()
        } else {
            subject
        };
        Place(format!("{}:{subject}", component.as_str()))
    }

    /// The place of `subject` under `component` with the operation `op` that met the fault
    /// there, a fixed id such as `index.actor`: `<component>:<subject>:<op>`.
    pub fn met_by(component: Component, subject: &str, op: &'static str) -> Place {
        Place(format!("{}:{op}", Place::new(component, subject)))
    }

    /// `<component>:<subject>`.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The last segment of the path `s` (`/` or `\\`), or `s` itself.
fn file_name(s: &str) -> &str {
    s.rsplit(['/', '\\']).find(|p| !p.is_empty()).unwrap_or(s)
}

/// A file's subject (module docs): the exact file name of `s`, cut to [`MAX_SUBJECT_CHARS`]
/// ([`cut_name`]); empty when `s` names no file (separators alone).
fn exact_file_name(s: &str) -> String {
    let name = file_name(s);
    if name.contains(['/', '\\']) {
        return String::new();
    }
    cut_name(name)
}

/// The longest extension a cut name keeps, in characters (its dot not counted).
pub(crate) const MAX_EXTENSION_CHARS: usize = 16;

/// `name` cut to [`MAX_SUBJECT_CHARS`] characters: a longer name keeps its
/// extension (up to [`MAX_EXTENSION_CHARS`] letters and digits after its last dot) and loses
/// the end of its stem; one with no such extension loses its end.
pub(crate) fn cut_name(name: &str) -> String {
    if name.chars().count() <= MAX_SUBJECT_CHARS {
        return name.to_string();
    }
    match name.rsplit_once('.') {
        Some((stem, extension))
            if !stem.is_empty()
                && !extension.is_empty()
                && extension.chars().count() <= MAX_EXTENSION_CHARS
                && extension.chars().all(char::is_alphanumeric) =>
        {
            let keep = MAX_SUBJECT_CHARS - extension.chars().count() - 1;
            let stem: String = stem.chars().take(keep).collect();
            format!("{stem}.{extension}")
        }
        _ => name.chars().take(MAX_SUBJECT_CHARS).collect(),
    }
}

/// Whether `s` is an absolute path (module docs): it holds a `\` or `/`, and starts with one,
/// `~` or `%`, or has a `..` segment, a segment with a `:`, or a `Users` segment.
fn absolute(s: &str) -> bool {
    let s = s.replace('\\', "/");
    s.contains('/')
        && (s.starts_with(['/', '~', '%'])
            || s.split('/')
                .any(|p| p == ".." || p.contains(':') || p.eq_ignore_ascii_case("users")))
}

/// A workspace id: 16 lower-case hex digits.
fn is_workspace_id(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A backup drive's check: `backup.drive.<destination id>`.
fn is_drive_check(s: &str) -> bool {
    s.strip_prefix("backup.drive.")
        .is_some_and(is_destination_id)
}

/// The first GUID (`8-4-4-4-12` hex digits) in `s`, in lower case.
fn volume_guid(s: &str) -> Option<String> {
    let start = (0..s.len()).find(|&i| guid_at(s.as_bytes(), i))?;
    Some(s[start..start + GUID_LEN].to_ascii_lowercase())
}

/// A GUID's length in characters.
const GUID_LEN: usize = 36;

/// Whether a GUID (`8-4-4-4-12` hex digits) starts at byte `start` of `b`.
fn guid_at(b: &[u8], start: usize) -> bool {
    let Some(text) = b.get(start..start + GUID_LEN) else {
        return false;
    };
    text.iter().enumerate().all(|(i, c)| match i {
        8 | 13 | 18 | 23 => *c == b'-',
        _ => c.is_ascii_hexdigit(),
    })
}

/// `s` without its GUIDs.
fn without_guids(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut at = 0;
    while at < s.len() {
        if guid_at(b, at) {
            at += GUID_LEN;
        } else {
            let c = s[at..].chars().next().unwrap_or_default();
            out.push(c);
            at += c.len_utf8().max(1);
        }
    }
    out
}

/// A QML warning's subject and its Qt category, `<subject> (<category>)`; `None` when it ends in
/// no such category.
pub(crate) fn qml_category(s: &str) -> (&str, Option<&str>) {
    s.strip_suffix(')')
        .and_then(|s| s.rsplit_once(" ("))
        .filter(|(subject, category)| {
            !subject.is_empty() && !category.is_empty() && !category.contains([')', '/', '\\'])
        })
        .map_or((s, None), |(subject, category)| (subject, Some(category)))
}

/// A QML warning's subject: `<file>:<line> (<category>)`, the file kept as [`qml_file`] keeps it,
/// the line as it is and the category as a `qt:` place's.
fn qml(s: &str) -> String {
    let (at, category) = qml_category(s);
    let at = qml_at(at);
    match category.map(clean).filter(|c| !c.is_empty()) {
        Some(category) => format!("{at} ({category})"),
        None => at,
    }
}

/// `<file>:<line>` of a QML warning's subject.
fn qml_at(s: &str) -> String {
    match s.rsplit_once(':') {
        Some((file, line))
            if !file.is_empty() && !line.is_empty() && line.bytes().all(|b| b.is_ascii_digit()) =>
        {
            format!("{}:{line}", qml_file(file))
        }
        _ => qml_file(s),
    }
}

/// A QML warning's file (module docs): exact, a name alone or a relative path; an absolute
/// path's last segment only when the shared list keeps it, else `<path>`; cut to
/// [`MAX_SUBJECT_CHARS`] ([`cut_name`]).
fn qml_file(s: &str) -> String {
    let kept = if s.contains(['/', '\\']) {
        let s = s.replace('\\', "/");
        if absolute(&s) {
            match kept_file_name(&s) {
                Some(name) => name.to_string(),
                None => return PATH.to_string(),
            }
        } else {
            s.split('/')
                .filter(|p| !p.is_empty() && *p != ".")
                .collect::<Vec<_>>()
                .join("/")
        }
    } else {
        s.to_string()
    };
    cut_name(&kept)
}

/// `s` with its paths, ids and numbers dealt with (module docs), cut to [`MAX_SUBJECT_CHARS`].
fn clean(s: &str) -> String {
    if s == PATH {
        return PATH.to_string();
    }
    let s = without_guids(s);
    let cleaned = if s.contains(['/', '\\']) {
        let s = s.replace('\\', "/");
        let segments: Vec<&str> = s
            .split('/')
            .filter(|p| !p.is_empty() && *p != ".")
            .collect();
        let last;
        let kept = if absolute(&s) {
            // Its last segment, only as a file name the shared list keeps.
            let Some(name) = kept_file_name(&s) else {
                return PATH.to_string();
            };
            last = [name];
            &last[..]
        } else {
            &segments[..]
        };
        kept.iter()
            .map(|p| words(p, true))
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join("/")
    } else {
        words(&s, false)
    };
    cleaned.chars().take(MAX_SUBJECT_CHARS).collect()
}

/// One segment, its words and runs kept or dropped (module docs); `file` when it names a file.
fn words(s: &str, file: bool) -> String {
    let mut out = Words {
        file,
        ..Words::default()
    };
    let mut word = String::new();
    for c in s.chars() {
        if c.is_alphanumeric() || c == '_' {
            word.push(c);
            continue;
        }
        out.word(&word);
        word.clear();
        out.separator.get_or_insert(c);
    }
    out.word(&word);
    out.text
}

/// [`words`]' output so far.
#[derive(Default)]
struct Words {
    text: String,
    /// The first character between the last kept run and the next.
    separator: Option<char>,
    /// The segment names a file: its numbers go (module docs).
    file: bool,
}

impl Words {
    /// A word: letters, digits and `_`.
    fn word(&mut self, word: &str) {
        if word.is_empty() || is_temporary(word) {
            return;
        }
        for (i, run) in word.split('_').enumerate() {
            if i > 0 {
                self.separator.get_or_insert('_');
            }
            if let Some(kept) = kept_run(run, self.file) {
                if let Some(sep) = self.separator.take()
                    && !self.text.is_empty()
                {
                    self.text.push(sep);
                }
                self.text.push_str(&kept);
            }
        }
    }
}

/// Whether `word` is a temporary name: `tmp`, then digits among letters or `_`, or hex digits
/// alone (module docs).
fn is_temporary(word: &str) -> bool {
    let lower = word.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("tmp") else {
        return false;
    };
    let rest = rest.trim_matches('_');
    !rest.is_empty()
        && (rest.chars().any(|c| c.is_ascii_digit()) || rest.chars().all(|c| c.is_ascii_hexdigit()))
}

/// What a place keeps of a run of letters and digits (module docs): `None` when it is dropped.
fn kept_run(run: &str, file: bool) -> Option<String> {
    let chars = run.chars().count();
    if run.is_empty() || (chars >= ID_CHARS + 2 && run.chars().all(|c| c.is_ascii_hexdigit())) {
        return None;
    }
    if file && run.chars().any(char::is_numeric) {
        if chars >= ID_CHARS || run.chars().all(char::is_numeric) {
            return None;
        }
        return Some(run.chars().filter(|c| !c.is_numeric()).collect());
    }
    Some(run.to_string())
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn place(component: Component, subject: &str) -> String {
        Place::new(component, subject).as_str().to_string()
    }

    /// A file the core reads is placed by its exact file name alone: the same file read from
    /// any folder is one place, and two files are two, even when they differ only in numbers.
    #[test] // spec: QA-113
    fn a_file_place_is_its_file_name_alone() {
        assert_eq!(place(Component::File, "suite.toml"), "file:suite.toml");
        assert_eq!(
            place(
                Component::File,
                r"%USERPROFILE%\AppData\Local\lilith\suite.toml"
            ),
            "file:suite.toml"
        );
        assert_eq!(
            place(Component::File, "projects/p/assets/a/manifest.yaml"),
            "file:manifest.yaml"
        );
        assert_eq!(place(Component::File, "page2.toml"), "file:page2.toml");
        for name in [
            "ComfyUI_00001_.png",
            "clip.mp4",
            "2026-12-20_Sample Name_00001_.png",
            "Sample tmpa8x9k2.png",
            "Sample 3f2504e0-4f89-11d3-9a0c-0305e82c3301.png",
            "Sample_a1b2c3d4e5f6a7b8.png",
        ] {
            assert_eq!(
                place(Component::File, &format!(r"D:\Clients\Sample\out\{name}")),
                format!("file:{name}")
            );
        }
        assert_ne!(
            place(Component::File, "ComfyUI_00001_.png"),
            place(Component::File, "ComfyUI_00002_.png")
        );
        assert_eq!(place(Component::File, "/"), "file:-");
        let long = "a".repeat(MAX_SUBJECT_CHARS + 10);
        assert_eq!(
            place(Component::File, &long),
            format!("file:{}", &long[..MAX_SUBJECT_CHARS])
        );
        // A long name keeps its extension; its stem loses its end.
        let stem = "Sample Name ".repeat(25);
        let cut = place(Component::File, &format!(r"D:\x\{stem}.png"));
        assert_eq!(cut, format!("file:{}.png", &stem[..MAX_SUBJECT_CHARS - 4]));
        assert_eq!(
            place(Component::Qml, &format!("{stem}.qml:7")),
            format!("qml:{}.qml:7", &stem[..MAX_SUBJECT_CHARS - 4])
        );
        assert_ne!(
            place(Component::File, "suite.toml"),
            place(Component::File, "telemetry.db")
        );
    }

    #[test] // spec: QA-113
    fn a_place_keeps_its_component_and_plain_subject() {
        assert_eq!(place(Component::Engine, "comfyui"), "engine:comfyui");
        assert_eq!(place(Component::Process, "lil-image"), "process:lil-image");
        assert_eq!(
            place(Component::Check, "git.core_autocrlf"),
            "check:git.core_autocrlf"
        );
        assert_eq!(place(Component::Qt, "qt.qpa.fonts"), "qt:qt.qpa.fonts");
        assert_eq!(place(Component::Cap, "monthly"), "cap:monthly");
        assert_eq!(
            place(Component::Cap, "provider:openai2"),
            "cap:provider:openai2"
        );
        assert_eq!(
            place(Component::Hardware, "gpu_spill"),
            "hardware:gpu_spill"
        );
        assert_eq!(
            place(Component::Workspace, "0123456789abcdef"),
            "workspace:0123456789abcdef"
        );
        assert_eq!(
            place(
                Component::Volume,
                r"\\?\Volume{1B2C3D4E-0000-1111-2222-333344445555}\"
            ),
            "volume:1b2c3d4e-0000-1111-2222-333344445555"
        );
        assert_eq!(
            place(Component::Qml, "apps/lil-image/qml/Page2.qml:41"),
            "qml:apps/lil-image/qml/Page2.qml:41"
        );
        assert_eq!(
            place(Component::Qml, r"file:///C:/Users/Fake/proj/Main.qml:7"),
            "qml:Main.qml:7"
        );
        assert_eq!(place(Component::Engine, ""), "engine:-");
    }

    #[test] // spec: QA-113
    fn each_backup_drives_check_is_a_place_of_its_own() {
        for id in ["backup.drive.dst_0a1b2c3d", "backup.drive.dst_90817263"] {
            assert_eq!(place(Component::Check, id), format!("check:{id}"));
        }
        // An id at any other check's place goes, as from any subject.
        assert_eq!(
            place(Component::Check, "backup.age.dst_0a1b2c3d"),
            "check:backup.age.dst"
        );
    }

    #[test] // spec: QA-113
    fn ids_temporary_names_and_numbers_are_dropped() {
        let one = place(
            Component::Process,
            "render-j_0123456789abcdef-tmpa8x9k2.log",
        );
        let two = place(
            Component::Process,
            "render-j_fedcba9876543210-tmpzz71qq.log",
        );
        assert_eq!(one, two);
        assert_eq!(one, "process:render-j_log");
        // A QML warning's file is kept exactly.
        assert_eq!(
            place(Component::Qml, "run-2026-12-19T10:00:00Z.qml"),
            "qml:run-2026-12-19T10:00:00Z.qml"
        );
        // A word that merely begins with `tmp` is no temporary name.
        assert_eq!(
            place(Component::Qml, "apps/lil-image/qml/tmpl_loader.qml:3"),
            "qml:apps/lil-image/qml/tmpl_loader.qml:3"
        );
        assert_eq!(
            place(Component::Process, "tmpl_loader-tmp_4f2a1c"),
            "process:tmpl_loader"
        );
    }

    /// QA-118: a QML warning's category is part of its place, so two at one line are two; a file
    /// name that ends in brackets, and a place with no category, stay as they are.
    #[test] // spec: QA-118, QA-113
    fn a_qml_places_category_tells_two_warnings_at_one_line_apart() {
        for subject in [
            "apps/lil-ui-kit/qml/Theme.qml:3 (default)",
            "apps/lil-ui-kit/qml/Theme.qml:3 (qt.qml.binding)",
            "apps/lil-ui-kit/qml/Theme.qml (default)",
            "Page (2).qml:41 (js)",
            "Page (2).qml:41",
        ] {
            assert_eq!(place(Component::Qml, subject), format!("qml:{subject}"));
        }
        assert_eq!(
            place(Component::Qml, r"file:///D:/Clients/Sample/Main.qml:7 (js)"),
            "qml:Main.qml:7 (js)"
        );
        assert_eq!(
            place(Component::Qml, r"D:\Clients\Sample (js)"),
            "qml:<path> (js)"
        );
        // Read as a Qt category is: an id in it goes.
        assert_eq!(
            place(Component::Qml, "Main.qml:7 (net.0123456789abcdef)"),
            "qml:Main.qml:7 (net)"
        );
    }

    /// Only a path (of a component that isn't `file:` or `qml:`) loses its numbers.
    #[test] // spec: QA-113
    fn only_a_path_loses_its_numbers() {
        for (component, name) in [
            (Component::Engine, "llama3"),
            (Component::Process, "python3.11"),
            (Component::Check, "codec.h264"),
            (Component::Qt, "qt.qpa.win32"),
        ] {
            assert_eq!(
                place(component, name),
                format!("{}:{name}", component.as_str())
            );
        }
        // Ids go from any subject.
        assert_eq!(
            place(Component::Process, "python3.11-j_0123456789abcdef"),
            "process:python3.11-j"
        );
        assert_eq!(place(Component::Qml, "Page2.qml:41"), "qml:Page2.qml:41");
        assert_eq!(
            place(Component::Qml, "Sample tmpa8x9k2 Page_00001_.qml"),
            "qml:Sample tmpa8x9k2 Page_00001_.qml"
        );
        assert_eq!(
            place(Component::Process, "logs/run2.11.log"),
            "process:logs/run.log"
        );
    }

    #[test] // spec: QA-113
    fn a_profile_path_without_its_drive_keeps_its_file_name_alone() {
        assert_eq!(
            place(Component::Qml, r"Users\someone\Documents\x.qml:5"),
            "qml:x.qml:5"
        );
        // A last segment that is no file name the shared list keeps goes.
        assert_eq!(
            place(Component::Process, "users/someone/AppData/run.log"),
            "process:<path>"
        );
    }

    /// Outside a file's place, an absolute path's last segment stays
    /// only as a file name the shared list keeps; a folder, a path that ends in a separator,
    /// and any other name go. A file's place keeps its exact file name:
    /// the live store keeps it, and the shareable bundle numbers it.
    #[test] // spec: QA-113
    fn an_absolute_path_keeps_only_a_listed_file_name() {
        for (subject, file) in [
            (r"D:\Clients\Sample", "file:Sample"),
            (r"E:\Sample", "file:Sample"),
            (r"D:\Clients\Sample\", "file:Sample"),
            (r"not found at D:\Clients\Sample", "file:Sample"),
            (
                r"D:\Clients\Sample\out\portrait_00001_.png",
                "file:portrait_00001_.png",
            ),
            (r"\\nas\Clients\Sample.txt", "file:Sample.txt"),
        ] {
            for component in [Component::Process, Component::Qml] {
                assert_eq!(
                    place(component, subject),
                    format!("{}:<path>", component.as_str()),
                    "{subject}"
                );
            }
            assert_eq!(place(Component::File, subject), file, "{subject}");
        }
        // Two different output files are two places.
        let (a, b) = (
            place(Component::File, r"D:\Clients\Sample\out\portrait.png"),
            place(Component::File, r"D:\Clients\Sample\out\landscape.png"),
        );
        assert_eq!(
            (a.as_str(), b.as_str()),
            ("file:portrait.png", "file:landscape.png")
        );
        assert_eq!(
            place(Component::File, r"D:\Clients\Sample\layout.json"),
            "file:layout.json"
        );
        assert_eq!(
            place(Component::Qml, r"file:///D:/Clients/Sample/Main.qml:7"),
            "qml:Main.qml:7"
        );
        // An app's report already cut stays cut.
        assert_eq!(place(Component::File, "<path>"), "file:<path>");
    }

    /// Two values of one kind of noise in a subject: what differs from one occurrence of the
    /// same problem to the next. `file` adds the numbers a file name holds (a counter, a
    /// timestamp) to the ids (a job id, a temporary name, a long number, a GUID).
    fn noise(file: bool) -> impl Strategy<Value = (String, String)> {
        let ids: [fn() -> BoxedStrategy<String>; 4] = [
            || "[0-9a-f]{16}".prop_map(|h| format!("j_{h}")).boxed(),
            // A temporary name holds a digit (module docs).
            || {
                ("[a-z_]{0,5}", "[0-9]", "[a-z0-9_]{0,5}")
                    .prop_map(|(a, d, b)| format!("tmp{a}{d}{b}"))
                    .boxed()
            },
            || "[0-9]{8,12}".boxed(),
            || "[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}".boxed(),
        ];
        let numbers: [fn() -> BoxedStrategy<String>; 2] = [
            || "[0-9]{1,12}".boxed(),
            || "[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z".boxed(),
        ];
        let kinds: Vec<fn() -> BoxedStrategy<String>> = if file {
            ids.into_iter().chain(numbers).collect()
        } else {
            ids.into_iter().collect()
        };
        (0..kinds.len()).prop_flat_map(move |k| (kinds[k](), kinds[k]()))
    }

    fn component() -> impl Strategy<Value = Component> {
        prop_oneof![
            Just(Component::Engine),
            Just(Component::Process),
            Just(Component::Qml),
            Just(Component::Qt),
            Just(Component::Check),
            Just(Component::Cap),
            Just(Component::Hardware),
            Just(Component::File),
        ]
    }

    /// Where a file subject is: as it is, under the profile with its drive, or under it
    /// without.
    #[derive(Debug, Clone, Copy)]
    enum Under {
        Nothing,
        Profile,
        ProfileNoDrive,
    }

    proptest! {
        /// Review Focus 2: a place holds no digit of an id or a number and no path under the
        /// profile, and the same problem with other ids, temporary names and numbers has the
        /// same place. A `file:` place and a QML warning's file are the exception: the exact
        /// file name, and nothing of a folder under the profile.
        #[test] // spec: QA-113
        fn a_place_holds_no_ids_and_no_profile_path(
            component in component(),
            // Not hex, not `tmp…`: a word the place keeps.
            word in "[u-z][a-z]{1,6}",
            (first, second) in noise(true),
            sep in prop_oneof![Just('-'), Just('.'), Just(' ')],
            // Upper case, as nothing the place keeps is.
            user in "[A-Z]{3,10}",
            title in "[A-Z]{3,8}( [A-Z]{3,8})?",
            under in prop_oneof![Just(Under::Nothing), Just(Under::Profile), Just(Under::ProfileNoDrive)],
        ) {
            let users = "Users";
            let name = |noise: &str| format!("{word}{sep}{noise}{sep}log");
            let subject = |noise: &str| match under {
                Under::Nothing => name(noise),
                Under::Profile => format!(r"C:\{users}\{user}\Projects\{title}\{}", name(noise)),
                Under::ProfileNoDrive => format!(r"Users\{user}\Projects\{title}\{}", name(noise)),
            };
            // Only a file loses its numbers: a QML warning's, or a path.
            let component = match under {
                Under::Nothing => Component::Qml,
                _ => component,
            };
            let a = place(component, &subject(&first));
            if component == Component::File || matches!(under, Under::Nothing) {
                prop_assert_eq!(&a, &format!("{}:{}", component.as_str(), name(&first)));
                return Ok(());
            }
            let b = place(component, &subject(&second));
            prop_assert_eq!(&a, &b);
            prop_assert!(!a.chars().any(|c| c.is_ascii_digit()), "{}", a);
            prop_assert!(!a.contains(&user), "{} holds {}", a, user);
            prop_assert!(!a.contains("Users") && !a.contains("Projects"), "{}", a);
            prop_assert!(!a.contains(&title), "{} holds {}", a, title);
            // Any other component's absolute path is `<path>`.
            prop_assert_eq!(&a, &format!("{}:<path>", component.as_str()));
        }

        /// A name that is no file (an engine id, a process name, a check id, a Qt category)
        /// loses its ids and temporary names and keeps its own numbers.
        #[test] // spec: QA-113
        fn a_name_keeps_its_numbers_and_loses_its_ids(
            component in prop_oneof![
                Just(Component::Engine),
                Just(Component::Process),
                Just(Component::Qt),
                Just(Component::Check),
                Just(Component::Cap),
                Just(Component::Hardware),
            ],
            word in "[u-z][a-z]{1,6}",
            name in prop_oneof![Just("llama3"), Just("python3.11"), Just("h264")],
            (first, second) in noise(false),
            sep in prop_oneof![Just('-'), Just('.'), Just(' ')],
        ) {
            let subject = |noise: &str| format!("{word}{sep}{noise}{sep}{name}");
            let a = place(component, &subject(&first));
            let b = place(component, &subject(&second));
            prop_assert_eq!(&a, &b);
            prop_assert!(a.starts_with(&format!("{}:{word}", component.as_str())), "{}", a);
            prop_assert!(a.ends_with(name), "{} lost {}", a, name);
        }
    }
}
