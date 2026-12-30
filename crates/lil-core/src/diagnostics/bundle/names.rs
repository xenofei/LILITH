//! What a bundle hides besides [`crate::redact`]'s values (QA-084; [`super`], "Two forms" and
//! "One funnel"): the names the shareable form numbers ([`number_nodes`], [`NameFields`],
//! [`Numbering`]), what a crash said ([`without_crash_messages`]), and the paths both forms
//! leave out ([`without_paths`], [`redact_lines`]).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Mutex;

use lil_platform::Env;
use lil_protocol::codes;
use serde_json::Value;

use super::{INBOX_TAKE_OP, MEDIA_EXTENSIONS, Marked, SUITE_FILE_NAMES, Sentinels};
use crate::diagnostics::place::{MAX_EXTENSION_CHARS, MAX_SUBJECT_CHARS};
use crate::diagnostics::{Diagnostics, lock};
use crate::engines::comfyui::MODEL_EXTENSIONS;
use crate::events::panics::shared_location;
use crate::redact::{Compiled, Edit, Removed, kind, move_marks};

/// The custom nodes of the shareable form's entries as `custom node <n>`: a
/// node's name is its `custom_nodes` folder, which may be one you made, and the suite keeps no
/// list of the nodes it knows, so no name stays; each node's version and commit stay. A name
/// has one number in every entry (`engines.json`'s captures and changes, `finding.json`'s
/// records and "what changed" fields), from 1 in the order of the names. The full form keeps
/// the names.
pub(super) fn number_nodes(entries: &mut [(&'static str, Value, bool)], sentinels: Sentinels) {
    let mut names = BTreeSet::new();
    for (name, value, full_only) in entries.iter_mut() {
        if !*full_only {
            each_node_name(name, value, &mut |node| {
                names.insert(node.clone());
            });
        }
    }
    let numbers: BTreeMap<String, usize> = names
        .into_iter()
        .enumerate()
        .map(|(i, name)| (name, i + 1))
        .collect();
    for (name, value, full_only) in entries.iter_mut() {
        if !*full_only {
            each_node_name(name, value, &mut |node| {
                if let Some(n) = numbers.get(node.as_str()) {
                    *node = sentinels.wrap(kind::CUSTOM_NODE, &format!("custom node {n}"));
                }
            });
        }
    }
}

/// The names of your projects, assets and collections in the shareable form, numbered where
/// the suite writes one as a field: the value of a JSON key [`NameFields::kind_of`] lists, in
/// an entry (a finding's data) or in a log's JSON line. A name gets its number at first sight,
/// from 1 for each kind, and has that label everywhere in the bundle. The suite never writes
/// such a name into a sentence of its own (`ErrorBody::about`), so no text is searched for it.
#[derive(Debug, Default)]
pub(super) struct NameFields {
    /// Each name seen, with its kind, lower-cased, and its number.
    numbers: HashMap<(&'static str, String), usize>,
}

impl NameFields {
    /// The kind of the name under `key`, and what of the value stands before the name.
    fn kind_of(key: &str) -> Option<(&'static str, &'static str)> {
        match key {
            "project" => Some((kind::PROJECT, "")),
            "asset" | "asset_id" => Some((kind::ASSET, "")),
            "collection" => Some((kind::COLLECTION, "")),
            // An event's topic: `project:<slug>` is the one that holds a name with no path.
            "topic" => Some((kind::PROJECT, "project:")),
            _ => None,
        }
    }

    /// The JSON `text`, its replacements `marks`, with its names numbered and marked.
    pub(super) fn entry(&mut self, text: &str, marks: Vec<Removed>) -> Marked {
        self.numbered(std::iter::once(text), marks)
    }

    /// [`NameFields::entry`] of a log's text, each line on its own.
    pub(super) fn lines(&mut self, text: &str, marks: Vec<Removed>) -> Marked {
        self.numbered(text.split_inclusive('\n'), marks)
    }

    fn numbered<'a>(
        &mut self,
        parts: impl Iterator<Item = &'a str>,
        mut marks: Vec<Removed>,
    ) -> Marked {
        let mut out = String::new();
        let mut swaps = Swaps::default();
        let mut at = 0;
        for part in parts {
            // Where the value of a key of the list starts, with its kind and prefix.
            let mut value: Option<(usize, &'static str, &'static str)> = None;
            let (mut from, mut copied) = (0, 0);
            while let Some(open) = part[from..].find('"').map(|i| from + i) {
                let Some(end) = string_end(part, open) else {
                    break;
                };
                let token = &part[open + 1..end - 1];
                let after = part[end..].trim_start();
                from = end;
                if let Some(rest) = after.strip_prefix(':') {
                    let starts = part.len() - rest.trim_start().len();
                    value = Self::kind_of(token).map(|(kind, prefix)| (starts, kind, prefix));
                    continue;
                }
                let Some((_, kind, prefix)) = value.take().filter(|(starts, ..)| *starts == open)
                else {
                    continue;
                };
                let Some(name) = token.strip_prefix(prefix) else {
                    continue;
                };
                // Nothing to number: no name, or one a rule or the path rule took whole.
                if name.is_empty() || (name.starts_with('<') && name.ends_with('>')) {
                    continue;
                }
                let known = (kind, name.to_lowercase());
                let n = if let Some(n) = self.numbers.get(&known) {
                    *n
                } else {
                    let n = 1 + self.numbers.keys().filter(|(k, _)| *k == kind).count();
                    self.numbers.insert(known, n);
                    n
                };
                let start = open + 1 + prefix.len();
                out.push_str(&part[copied..start]);
                let label = format!("{kind} {n}");
                swaps.push(at + start, at + end - 1, &out, &label);
                out.push_str(&label);
                copied = end - 1;
            }
            out.push_str(&part[copied..]);
            at += part.len();
        }
        move_marks(&mut marks, &swaps.edits);
        marks.append(&mut swaps.removed);
        marks.sort_by_key(|m| (m.start, m.len));
        Marked { text: out, marks }
    }
}

/// The end of the JSON string that opens at byte `open` of `text`, after its closing quote (the
/// next `"` no `\` escapes).
fn string_end(text: &str, open: usize) -> Option<usize> {
    let mut escaped = false;
    text[open + 1..].char_indices().find_map(|(i, c)| {
        let end = c == '"' && !escaped;
        escaped = c == '\\' && !escaped;
        end.then_some(open + 1 + i + 1)
    })
}

/// The dotted path of a node's field in "what changed" (`comfyui.nodes.<name>`), before its
/// name.
const NODE_FIELD: &str = "comfyui.nodes.";

/// `f` on each custom node's name in the entry `entry` ([`number_nodes`]).
fn each_node_name(entry: &str, value: &mut Value, f: &mut dyn FnMut(&mut String)) {
    fn in_list(list: Option<&mut Value>, f: &mut dyn FnMut(&mut String)) {
        for node in list.and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(Value::String(name)) = node.get_mut("name") {
                f(name);
            }
        }
    }
    fn in_changes(changes: Option<&mut Value>, f: &mut dyn FnMut(&mut String)) {
        let fields = changes
            .and_then(|c| c.get_mut("fields"))
            .and_then(Value::as_array_mut);
        for field in fields.into_iter().flatten() {
            if let Some(Value::String(path)) = field.get_mut("field")
                && let Some(name) = path.strip_prefix(NODE_FIELD)
            {
                let mut name = name.to_string();
                f(&mut name);
                *path = format!("{NODE_FIELD}{name}");
            }
        }
    }
    match entry {
        "engines.json" => {
            let Some(environment) = value.get_mut("environment") else {
                return;
            };
            let captures = environment
                .get_mut("captures")
                .and_then(Value::as_array_mut);
            for capture in captures.into_iter().flatten() {
                in_list(capture.get_mut("nodes"), f);
            }
            let changes = environment.get_mut("changes").and_then(Value::as_array_mut);
            for change in changes.into_iter().flatten() {
                if change["what"] == "node"
                    && let Some(Value::String(name)) = change.get_mut("name")
                {
                    f(name);
                }
            }
        }
        "finding.json" => {
            in_changes(value.get_mut("what_changed"), f);
            let occurrences = value.get_mut("occurrences").and_then(Value::as_array_mut);
            for occurrence in occurrences.into_iter().flatten() {
                let nodes = occurrence
                    .get_mut("record")
                    .and_then(|r| r.get_mut("comfyui"))
                    .and_then(|c| c.get_mut("nodes"));
                in_list(nodes, f);
                in_changes(occurrence.get_mut("what_changed"), f);
            }
        }
        _ => {}
    }
}

/// The default workspace's `registry/models.yaml`: the
/// SHA-256s (bare lowercase hex) of the model files it records as from a hub (a file's
/// `source`), and each file's name with its SHA-256 when it has one; none without a workspace
/// or a registry that can be read. Nothing is looked up anywhere else.
pub(super) fn registry_models(env: &Env) -> (HashSet<String>, Vec<(String, Option<String>)>) {
    let workspace = crate::workspace::default_of(env).map(|w| w.path);
    let (registry, _) = crate::engines::comfyui::inventory::read_registry(workspace.as_deref());
    let mut hub = HashSet::new();
    let mut names = Vec::new();
    for model in registry {
        hub.extend(model.hub_files.into_iter().map(|(hash, _)| hash));
        names.extend(model.file_names);
    }
    (hub, names)
}

/// The suite's QML files, repo-relative, one a line: every `.qml`, `.js` and `.mjs` file the
/// build ships in a Qt resource. Checked in, and checked against the build's own generated
/// resource files at PR-ready (the CTest `suite_qml_list_matches_cmake`, label `deploy`, which
/// writes the new text to `build/<preset>/suite_qml.new.txt` on a mismatch; copy it over the
/// list). It can't see QML CMake doesn't build: a cxx-qt module's in a `build.rs`, QML read
/// from disk, or a hand-written `.qrc` (none exists). The lil-core test `suite_qml_list` checks
/// that each listed file exists and that the list is sorted, with no duplicate.
const SUITE_QML_FILES: &str = include_str!("../suite_qml.txt");

/// What the shareable form numbers: each exact name it swaps for its label in every entry,
/// the file and QML places both forms keep whole from the path rule, and what the model
/// backstop keeps.
///
/// - **A file place** (`file:<name>`) of a finding Diagnostics holds keeps its name when the
///   name is one of [`SUITE_FILE_NAMES`]. Any other becomes `file:inbox file <n>` when the
///   Inbox's taking of ComfyUI's outputs ever met it ([`INBOX_TAKE_OP`]), else
///   `file:file <n>`, the two counted apart from 1 in the order of the names, with its
///   extension when that is one of [`lil_platform::path_text::KEPT_EXTENSIONS`] or
///   [`MEDIA_EXTENSIONS`].
/// - **A QML place** (`qml:<file>[:<line>][ (<category>)]`) keeps its file when it is the suite's own: one
///   of [`SUITE_QML_FILES`], the files of the QML modules the apps bundle, by its repo path or
///   its name alone, or `<path>`. Any other file, whatever its shape, is
///   numbered as a file place's name is, the same name one label; a relative path's name
///   alone is swapped for that label too.
/// - The name of a numbered place is swapped for its label wherever that exact text stands
///   (in any case, not inside a longer run of letters and digits): in the finding, its
///   messages and details, `errors.json` and the logs. A name the place cut (over
///   [`MAX_SUBJECT_CHARS`]) is swapped whole: its kept start, then anything within one name up
///   to its extension. The id of a finding at such a place, a hash of the
///   place, becomes `finding <n>`.
/// - **A model file** ([`Numbering::number_models`]) keeps its name only when its SHA-256 is
///   a hub file's; any other is `model <n>.<extension>`, its name swapped wherever it stands
///   as a whole model name; any other model name is numbered after them by the backstop
///   ([`Numbering::unknown_models`]).
#[derive(Debug, Default)]
pub(super) struct Numbering {
    /// Each name or finding id swapped, ASCII lower-cased, and its label.
    pub(super) words: BTreeMap<String, String>,
    /// The names of [`Numbering::words`] that are model files' (swapped only as whole model
    /// names).
    pub(super) model_words: HashSet<String>,
    /// Each name a place cut: its kept stem and its `.<extension>`, both
    /// ASCII lower-cased, and its label.
    pub(super) long: Vec<(String, String, String)>,
    /// Every finding's file and QML place, kept whole from the path rule in both forms.
    pub(super) places: HashSet<String>,
    /// The names of the model files from a hub, ASCII lower-cased: the backstop keeps them.
    pub(super) hub_names: HashSet<String>,
    /// The model files' labels, ASCII lower-cased: the backstop keeps them.
    pub(super) model_labels: HashSet<String>,
    /// How many model files are numbered: the backstop's numbers come after.
    pub(super) models: usize,
    /// Each model name the backstop numbered, lower-cased, and its number.
    pub(super) unknown: Mutex<BTreeMap<String, usize>>,
}

/// A QML place's file: `<file>` of `<file>:<line>`, or the whole subject with no line, without
/// the Qt category after it ([`crate::diagnostics::place::qml_category`]).
fn qml_place_file(subject: &str) -> &str {
    let (subject, _) = crate::diagnostics::place::qml_category(subject);
    match subject.rsplit_once(':') {
        Some((file, line)) if !line.is_empty() && line.bytes().all(|b| b.is_ascii_digit()) => file,
        _ => subject,
    }
}

/// Whether a QML place's file is the suite's own ([`Numbering`]): `<path>`, or one of
/// [`SUITE_QML_FILES`] by its repo path or its name alone.
fn suite_qml_file(file: &str) -> bool {
    file == lil_platform::path_text::PATH
        || SUITE_QML_FILES.lines().map(str::trim).any(|suite| {
            !suite.is_empty()
                && (suite == file || suite.rsplit('/').next().is_some_and(|name| name == file))
        })
}

impl Numbering {
    /// The file and QML places of the findings `diagnostics` holds, numbered (above). It takes
    /// the findings' lock: call it with no other lock held.
    pub(super) fn of(diagnostics: &Diagnostics) -> Numbering {
        let found = lock(&diagnostics.findings).at_places(INBOX_TAKE_OP);
        let mut numbering = Numbering::default();
        // Each numbered name, whether the Inbox met it, and its findings' ids.
        let mut names: BTreeMap<String, (bool, BTreeSet<String>)> = BTreeMap::new();
        for (id, place, inbox) in found {
            let (name, own) = match place.split_once(':') {
                Some(("file", name)) => (
                    name.to_string(),
                    SUITE_FILE_NAMES
                        .iter()
                        .any(|f| f.eq_ignore_ascii_case(name)),
                ),
                Some(("qml", subject)) => {
                    let file = qml_place_file(subject);
                    (file.to_string(), suite_qml_file(file))
                }
                _ => continue,
            };
            numbering.places.insert(place);
            if name.is_empty() || own {
                continue;
            }
            let held = names.entry(name).or_default();
            held.0 |= inbox;
            held.1.insert(id);
        }
        let (mut inbox_files, mut other_files, mut ids) = (0, 0, 0);
        for (name, (inbox, place_ids)) in names {
            let label = if inbox {
                inbox_files += 1;
                format!("inbox file {inbox_files}{}", kept_extension(&name))
            } else {
                other_files += 1;
                format!("file {other_files}{}", kept_extension(&name))
            };
            let key = name.to_ascii_lowercase();
            if name.chars().count() >= MAX_SUBJECT_CHARS {
                // Its kept extension as `cut_name` keeps one, else none: the rest of the name.
                let (stem, extension) = match key.rsplit_once('.') {
                    Some((stem, extension))
                        if !stem.is_empty()
                            && !extension.is_empty()
                            && extension.chars().count() <= MAX_EXTENSION_CHARS
                            && extension.chars().all(char::is_alphanumeric) =>
                    {
                        (stem.to_string(), format!(".{extension}"))
                    }
                    _ => (key.clone(), String::new()),
                };
                numbering.long.push((stem, extension, label.clone()));
            }
            if let Some((_, last)) = key.rsplit_once('/') {
                numbering
                    .words
                    .entry(last.to_string())
                    .or_insert(label.clone());
            }
            numbering.words.entry(key).or_insert(label);
            for id in place_ids {
                ids += 1;
                numbering
                    .words
                    .entry(id.to_ascii_lowercase())
                    .or_insert(format!("finding {ids}"));
            }
        }
        numbering
    }

    /// The model files the shareable form shows: those of
    /// `entries` (`finding.json`'s records and "what changed" fields) and of `seen` (the
    /// inventory's and the registry's files, each name with its SHA-256 when known). A file
    /// whose SHA-256 is one of `hub` keeps its name; any other is `model <n>`, with its name's
    /// extension, the same file (by its SHA-256, or by its name when it has none) one number
    /// in every entry, from 1 in the order of the names. A name that only files not from a
    /// hub hold is swapped wherever it stands too.
    pub(super) fn number_models(
        &mut self,
        entries: &mut [(&'static str, Value, bool)],
        hub: &HashSet<String>,
        seen: &[(String, Option<String>)],
        sentinels: Sentinels,
    ) {
        // The file a site names: the SHA-256 of its first file not from a hub, or its name
        // when it has no hash; `None` when every file it names is from a hub.
        let file_of = |id: &str, hashes: &[String]| -> Option<String> {
            if hashes.is_empty() {
                return Some(format!("name:{}", id.to_ascii_lowercase()));
            }
            hashes.iter().find(|h| !hub.contains(*h)).cloned()
        };
        let mut files: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut hub_names: HashSet<String> = HashSet::new();
        let mut add = |id: &str, hashes: &[String]| match file_of(id, hashes) {
            Some(file) => {
                files
                    .entry(id.to_ascii_lowercase())
                    .or_default()
                    .insert(file);
            }
            None => {
                hub_names.insert(id.to_ascii_lowercase());
            }
        };
        for (name, value, full_only) in entries.iter_mut() {
            if !*full_only {
                each_model(name, value, &mut |id, hashes| add(id, hashes));
            }
        }
        for (name, hash) in seen {
            if !name.trim().is_empty() {
                add(name.trim(), hash.as_slice());
            }
        }
        // Each file's number; a name's label is that number with the name's own extension.
        let mut numbers: HashMap<String, usize> = HashMap::new();
        for ids_files in files.values() {
            for file in ids_files {
                let n = numbers.len() + 1;
                numbers.entry(file.clone()).or_insert(n);
            }
        }
        let mut made: HashSet<String> = HashSet::new();
        let mut label = |id: &str, n: usize| {
            let label = format!("model {n}{}", extension_of(id));
            made.insert(label.to_ascii_lowercase());
            label
        };
        for (name, value, full_only) in entries.iter_mut() {
            if !*full_only {
                each_model(name, value, &mut |id, hashes| {
                    if let Some(n) = file_of(id, hashes).and_then(|f| numbers.get(&f)) {
                        *id = sentinels.wrap(kind::MODEL, &label(id, *n));
                    }
                });
            }
        }
        for (id, ids_files) in files {
            if hub_names.contains(&id) {
                continue;
            }
            if let Some(n) = ids_files.iter().next().and_then(|f| numbers.get(f)) {
                let label = label(&id, *n);
                self.model_words.insert(id.clone());
                self.words.entry(id).or_insert(label);
            }
        }
        self.models = numbers.len();
        self.model_labels.extend(made);
        self.hub_names.extend(hub_names);
    }

    /// `text` as the shareable form holds it, and how many values were replaced: first each
    /// name and id of [`Numbering::words`] swapped for its label wherever it stands
    /// ([`Numbering::swap`]), then, in the text between the labels, each model file name the
    /// bundle doesn't know numbered ([`Numbering::unknown_models`]). So a known name is swapped
    /// whole before the backstop could cut it, and the backstop never reads a label.
    #[cfg(test)]
    pub(super) fn text(&self, text: &str) -> (String, u32) {
        let (out, n) = self.numbered(text, None);
        let (marked, marks) = self.marked(text, Vec::new());
        assert_eq!(marked, out, "the marked swaps of {text:?}");
        assert_eq!(marks.len(), n as usize, "{text:?}: {marks:?}");
        (out, n)
    }

    /// The marked pass of [`Numbering::text`] (PDF-R17): its text, and `marks` (the
    /// replacements made in `text` before, in its bytes) moved with its swaps, then a
    /// [`Removed`] for each swap, of its label's kind ([`label_kind`]), sorted by where they
    /// start.
    pub(super) fn marked(&self, text: &str, mut marks: Vec<Removed>) -> (String, Vec<Removed>) {
        let mut swaps = Swaps::default();
        let (out, _) = self.numbered(text, Some(&mut swaps));
        move_marks(&mut marks, &swaps.edits);
        marks.append(&mut swaps.removed);
        marks.sort_by_key(|m| (m.start, m.len));
        (out, marks)
    }

    /// [`Numbering::text`], its swaps recorded in `swaps` when given.
    fn numbered(&self, text: &str, mut swaps: Option<&mut Swaps>) -> (String, u32) {
        let mut out = String::with_capacity(text.len());
        let mut n = 0u32;
        let mut at = 0;
        for piece in self.swap(text) {
            match piece {
                Piece::Label(label, len) => {
                    if let Some(swaps) = swaps.as_deref_mut() {
                        swaps.push(at, at + len, &out, label);
                    }
                    out.push_str(label);
                    n += 1;
                    at += len;
                }
                Piece::Text(text) => {
                    n += self.unknown_models(text, at, &mut out, swaps.as_deref_mut());
                    at += text.len();
                }
            }
        }
        (out, n)
    }

    /// `text` cut into its own text and the labels of the names of [`Numbering::words`] and
    /// [`Numbering::long`] it holds, each swapped wherever that exact text stands, in any case,
    /// but within a longer run of letters and digits. A word of letters alone right before a
    /// `:` and a character that isn't white space, with no `:` right before it, is a place's
    /// component or a scheme (`file:`, `process:`), not a name. A model file's name is swapped
    /// only where it stands as a whole model name, its words back to where the backstop would
    /// start it its own ([`name_start`]); elsewhere the backstop numbers the whole name. Any
    /// other name inside the model name the backstop takes at the next model extension on its
    /// line (`Sample.safetensors` or `Other Sample Name.safetensors` for a place `Sample`) is
    /// left to the backstop, which numbers that model name whole.
    fn swap<'a>(&'a self, text: &'a str) -> Vec<Piece<'a>> {
        if self.words.is_empty() && self.long.is_empty() {
            return vec![Piece::Text(text)];
        }
        // The words by their first character in lower case, longest first.
        let mut by_first: HashMap<char, Vec<(&str, &str)>> = HashMap::new();
        for (word, label) in &self.words {
            if let Some(first) = word.chars().next() {
                by_first
                    .entry(lower(first))
                    .or_default()
                    .push((word, label));
            }
        }
        for list in by_first.values_mut() {
            list.sort_by_key(|(word, _)| std::cmp::Reverse(word.len()));
        }
        let mut pieces = Vec::new();
        // Where the text not yet cut starts, where the next character is, and the one before.
        let (mut from, mut i) = (0, 0);
        let mut before: Option<char> = None;
        while let Some(c) = text[i..].chars().next() {
            let starts = before.is_none_or(|b| !b.is_alphanumeric());
            let after_colon = before == Some(':');
            let long = || {
                self.long.iter().find_map(|(stem, extension, label)| {
                    let stem_end = i + matched(&text[i..], stem)?;
                    // A stem whose cut only seemed to keep an extension ends as one with none.
                    long_end(text, stem_end, extension)
                        .or_else(|| long_end(text, stem_end, ""))
                        .map(|end| (end, label.as_str()))
                })
            };
            let word = || {
                by_first.get(&lower(c)).and_then(|list| {
                    list.iter().find_map(|(word, label)| {
                        let end = i + matched(&text[i..], word)?;
                        // A model file's name only as a whole model name; any other name
                        // not inside a model name, which the backstop numbers whole.
                        let whole = if self.model_words.contains(*word) {
                            let line = text[..i].rfind('\n').map_or(0, |at| at + 1);
                            name_start(&text[line..], i - line) == i - line
                        } else {
                            !self.in_model_name(text, i)
                        };
                        (whole && ends_name(text, end, word, after_colon)).then_some((end, *label))
                    })
                })
            };
            match starts.then(|| long().or_else(word)).flatten() {
                Some((end, label)) => {
                    if from < i {
                        pieces.push(Piece::Text(&text[from..i]));
                    }
                    pieces.push(Piece::Label(label, end - i));
                    before = text[..end].chars().next_back();
                    (from, i) = (end, end);
                }
                None => {
                    before = Some(c);
                    i += c.len_utf8();
                }
            }
        }
        if from < text.len() {
            pieces.push(Piece::Text(&text[from..]));
        }
        pieces
    }

    /// The backstop for model names: pushes `text` to `out` with each name
    /// that ends in a model extension ([`MODEL_EXTENSIONS`], not inside a longer run of letters
    /// and digits) numbered `model <n>.<extension>`, after the model files' numbers, one
    /// number per name in the bundle, unless the whole name is a hub file's name or a model
    /// label (kept) or a known model file's name (its label). A name reaches back as
    /// [`name_start`] says, and at least to the start of a known model file's name it ends
    /// in, whatever marks that holds; one with no letter or digit before its extension
    /// (`*.safetensors`) is no name. It errs toward hiding: words before a name with no mark
    /// or lead-in between go with it. Returns how many it replaced.
    /// `text` stands at byte `offset` of what is numbered; each swap is recorded in `swaps`
    /// when given.
    fn unknown_models(
        &self,
        text: &str,
        offset: usize,
        out: &mut String,
        mut swaps: Option<&mut Swaps>,
    ) -> u32 {
        let mut n = 0u32;
        let mut line_at = offset;
        for line in text.split_inclusive('\n') {
            // Where the text not yet pushed starts.
            let mut from = 0;
            let mut i = 0;
            while let Some(dot) = line[i..].find('.').map(|d| i + d) {
                i = dot + 1;
                let Some(end) = model_extension_end(line, dot) else {
                    continue;
                };
                i = end;
                let mut start = name_start(line, dot);
                if let Some(known) = self.model_word_start(line, end)
                    && known < start
                {
                    start = name_start(line, known);
                }
                if !line[start..dot].chars().any(char::is_alphanumeric) {
                    continue;
                }
                let name = &line[start..end].to_ascii_lowercase();
                let label = if self.hub_names.contains(name) || self.model_labels.contains(name) {
                    continue;
                } else if let Some(label) = self.words.get(name) {
                    label.clone()
                } else {
                    self.unknown_label(&line[start..end])
                };
                out.push_str(&line[from..start]);
                if let Some(swaps) = swaps.as_deref_mut() {
                    swaps.push(line_at + start, line_at + end, out, &label);
                }
                out.push_str(&label);
                n += 1;
                from = end;
            }
            out.push_str(&line[from..]);
            line_at += line.len();
        }
        n
    }

    /// Whether byte `i` of `text` is inside the model name the backstop
    /// ([`Numbering::unknown_models`]) takes at the next model extension on its line.
    fn in_model_name(&self, text: &str, i: usize) -> bool {
        let start = text[..i].rfind('\n').map_or(0, |at| at + 1);
        let line = &text[start..text[i..].find('\n').map_or(text.len(), |at| i + at)];
        let at = i - start;
        let Some((dot, end)) = line[at..]
            .match_indices('.')
            .find_map(|(d, _)| model_extension_end(line, at + d).map(|end| (at + d, end)))
        else {
            return false;
        };
        let mut from = name_start(line, dot);
        if let Some(known) = self.model_word_start(line, end)
            && known < from
        {
            from = name_start(line, known);
        }
        from <= at
    }

    /// Where the longest known model file's name ([`Numbering::model_words`]) that `line`
    /// holds ending at byte `end` starts, in any ASCII case and not inside a longer run of
    /// letters and digits.
    fn model_word_start(&self, line: &str, end: usize) -> Option<usize> {
        let head = line[..end].to_ascii_lowercase();
        self.model_words
            .iter()
            .filter(|word| {
                head.ends_with(word.as_str())
                    && !head[..end - word.len()]
                        .chars()
                        .next_back()
                        .is_some_and(char::is_alphanumeric)
            })
            .map(|word| end - word.len())
            .min()
    }

    /// The label of a model name the bundle doesn't know: `model <n>.<extension>`, its number
    /// after the model files' ([`Numbering::models`]), one per name in any case.
    fn unknown_label(&self, name: &str) -> String {
        let mut unknown = lock(&self.unknown);
        let next = self.models + unknown.len() + 1;
        let n = *unknown.entry(name.to_lowercase()).or_insert(next);
        format!("model {n}{}", extension_of(name))
    }
}

/// A stretch of text as [`Numbering::swap`] cuts it: the text's own, or a label it put in for
/// that many bytes.
enum Piece<'a> {
    Text(&'a str),
    Label(&'a str, usize),
}

/// The swaps [`Numbering::marked`] made: each an edit of the text, and its [`Removed`] in the
/// text it makes.
#[derive(Default)]
struct Swaps {
    edits: Vec<Edit>,
    removed: Vec<Removed>,
}

impl Swaps {
    /// Bytes `start..end` became `label`, which goes at the end of `out`.
    fn push(&mut self, start: usize, end: usize, out: &str, label: &str) {
        self.edits.push((start, end, label.len()));
        self.removed.push(Removed {
            kind: label_kind(label),
            start: out.len(),
            len: label.len(),
        });
    }
}

/// The kind of a numbered name by its label ([`Numbering`]): `custom node <n>`,
/// `model <n>[.ext]`, `inbox file <n>[.ext]`, `file <n>[.ext]` or `finding <n>`; or by a name
/// field's ([`NameFields`]).
fn label_kind(label: &str) -> &'static str {
    [
        ("custom node ", kind::CUSTOM_NODE),
        ("model ", kind::MODEL),
        ("inbox file ", kind::INBOX_FILE),
        ("file ", kind::FILE),
        ("finding ", kind::FINDING),
        ("project ", kind::PROJECT),
        ("asset ", kind::ASSET),
        ("collection ", kind::COLLECTION),
    ]
    .into_iter()
    .find_map(|(prefix, kind)| label.starts_with(prefix).then_some(kind))
    .unwrap_or(kind::FILE)
}

/// The ComfyUI phrases a model name follows in its log lines, in lower case:
/// the backstop never reaches back past one that opens a line or a
/// message ([`lead_in_end`]).
const MODEL_LEAD_INS: &[&str] = &[
    "requested to load",
    "loading",
    "loaded",
    "unloading",
    "unloaded",
];

/// The end of the model extension ([`MODEL_EXTENSIONS`], as the inventory reads them) whose `.` is
/// at byte `dot` of `line`, when one is there and no letter or digit follows it (so `.pt` never
/// ends a `.pth` early).
fn model_extension_end(line: &str, dot: usize) -> Option<usize> {
    let rest = &line[dot..];
    let ext = MODEL_EXTENSIONS.iter().find(|e| {
        rest.get(..e.len())
            .is_some_and(|r| r.eq_ignore_ascii_case(e))
            && !rest[e.len()..]
                .chars()
                .next()
                .is_some_and(char::is_alphanumeric)
    })?;
    Some(dot + ext.len())
}

/// Where the model name that ends at byte `dot` of `line` (its extension's dot) starts
/// ([`Numbering::unknown_models`]). It reaches back to the nearest of:
/// - a closing bracket whose opening bracket is before the model name before it, with a letter
///   or digit after it (`(A.pt), B`; the words before it are prose), an opening bracket that
///   no closing bracket of its kind after it closes (unless the stretch holds a closing
///   bracket that no opening bracket opens), a `"`, a backtick, a `=`, a `: `, or a `'` with
///   no letter or digit right before it (an apostrophe is in a name: `O'Brien`);
///   within a bracketed part (`(SDXL)`, `[v2]`, `(1)`) none of these ends it, and a closing
///   bracket that no opening bracket opens is part of the name (`Name v2)`);
/// - the end of a ComfyUI lead-in ([`lead_in_end`]);
/// - the end of the model name before it on the line;
/// - the line's start;
///
/// and leaves out the white space, `,` and `;` after that.
fn name_start(line: &str, dot: usize) -> usize {
    let head = &line[..dot];
    // The end of the model name before it.
    let from = head
        .match_indices('.')
        .filter_map(|(at, _)| model_extension_end(line, at).filter(|end| *end <= dot))
        .next_back()
        .unwrap_or(0);
    // The line's brackets up to the name, paired from the left, each closing bracket with the
    // nearest open one of its kind. Of the closing brackets after `from`: those whose opening
    // bracket is before `from` (they close around the name before), and whether one has none.
    let (mut open, mut paired) = (Vec::<(usize, char)>::new(), HashSet::new());
    let (mut outer, mut stray) = (HashSet::new(), false);
    for (at, c) in head.char_indices() {
        let opener = match c {
            '(' | '[' | '{' | '<' => {
                open.push((at, c));
                continue;
            }
            ')' => '(',
            ']' => '[',
            '}' => '{',
            '>' => '<',
            _ => continue,
        };
        if open.last().is_some_and(|(_, o)| *o == opener) {
            let (o, _) = open.pop().expect("an open bracket");
            if o >= from {
                paired.insert(o);
                paired.insert(at);
            } else if at >= from {
                outer.insert(at);
            }
        } else if at >= from {
            stray = true;
        }
    }
    let head = &line[from..dot];
    let mut depth = 0usize;
    let mut mark = None;
    let mut chars = head.char_indices().rev().peekable();
    while let Some((at, c)) = chars.next() {
        let free = depth == 0;
        match c {
            ')' | ']' | '}' | '>' if paired.contains(&(from + at)) => depth += 1,
            '(' | '[' | '{' | '<' if paired.contains(&(from + at)) => depth -= 1,
            // Right before the extension it closes around the name itself (`(A.pt, B).pt`).
            ')' | ']' | '}' | '>'
                if outer.contains(&(from + at))
                    && head[at + 1..].chars().any(char::is_alphanumeric) =>
            {
                mark = Some(at + 1);
                break;
            }
            '(' | '[' | '{' | '<' if !stray => {
                mark = Some(at + 1);
                break;
            }
            '"' | '`' | '=' if free => {
                mark = Some(at + 1);
                break;
            }
            '\'' if free && !chars.peek().is_some_and(|(_, b)| b.is_alphanumeric()) => {
                mark = Some(at + 1);
                break;
            }
            ':' if free && head[at + 1..].starts_with(' ') => {
                mark = Some(at + 2);
                break;
            }
            _ => {}
        }
    }
    let start = (from + mark.unwrap_or(0)).max(lead_in_end(line, dot));
    let rest = &line[start..dot];
    start + (rest.len() - rest.trim_start_matches([' ', '\t', ',', ';']).len())
}

/// The end of the ComfyUI lead-in ([`MODEL_LEAD_INS`]) before byte `dot` of `line`, with
/// white space after it, at the start of the line or of a quoted string (a JSON message),
/// after white space alone or after a log prefix that ends in `] ` or `: `;
/// 0 with none. A lead-in phrase anywhere else is the text's own, a
/// name's words among it.
fn lead_in_end(line: &str, dot: usize) -> usize {
    let lower = line[..dot].to_ascii_lowercase();
    MODEL_LEAD_INS
        .iter()
        .filter_map(|phrase| {
            lower
                .match_indices(phrase)
                .filter(|(at, _)| {
                    let before = &lower[..*at];
                    let trimmed = before.trim_end();
                    let opens = trimmed.is_empty()
                        || trimmed.ends_with('"')
                        || (trimmed.len() < before.len() && trimmed.ends_with([']', ':']));
                    opens && lower[at + phrase.len()..].starts_with(char::is_whitespace)
                })
                .map(|(at, _)| at + phrase.len())
                .last()
        })
        .max()
        .unwrap_or(0)
}

/// The end of a long name ([`Numbering::long`]) whose stem's kept start ends at `stem_end` of
/// `text`: the end of the first `extension` (with its dot, in any case) after it that ends a
/// name, within one name (no line break, tab, `"`, `\` or `/` before it, and at most
/// [`MAX_LONG_NAME_BYTES`] on). With no extension (its place kept none), the rest of the name:
/// up to the first of those, a `:` (no Windows name holds one) or the text's end, whatever
/// its place's cut left out. [`Numbering::swap`] falls back to that end when a stem's cut only
/// seemed to keep an extension (a dot in its first characters).
fn long_end(text: &str, stem_end: usize, extension: &str) -> Option<usize> {
    let rest = &text[stem_end..];
    if extension.is_empty() {
        // A Windows file name holds no `:`.
        let end = rest.find(['\n', '\r', '\t', '"', '\\', '/', ':']);
        return Some(stem_end + end.unwrap_or(rest.len()));
    }
    for (at, c) in rest.char_indices() {
        if at > MAX_LONG_NAME_BYTES || matches!(c, '\n' | '\r' | '\t' | '"' | '\\' | '/') {
            return None;
        }
        if let Some(n) = matched(&rest[at..], extension)
            && ends_name(text, stem_end + at + n, extension, false)
        {
            return Some(stem_end + at + n);
        }
    }
    None
}

/// How far past its kept start a long name's extension is looked for, in bytes.
const MAX_LONG_NAME_BYTES: usize = 4096;

/// `c` in lower case (its first character when that is more than one).
fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// How many bytes at the start of `text` are `word` in any case, character by character.
fn matched(text: &str, word: &str) -> Option<usize> {
    let mut chars = text.char_indices();
    for w in word.chars() {
        let (_, c) = chars.next()?;
        if !c.to_lowercase().eq(w.to_lowercase()) {
            return None;
        }
    }
    Some(chars.next().map_or(text.len(), |(at, _)| at))
}

/// Whether a match of `word` that ends at `end` of `text` ends a name: the text's end, or a
/// character that isn't a letter or digit. A word of letters alone right before a `:` and a
/// character that isn't white space is a place's component or a scheme (`file:`,
/// `process:`), not a name, unless a `:` comes right before it (`after_colon`: the subject of
/// `qml:<file>:<line>`).
fn ends_name(text: &str, end: usize, word: &str, after_colon: bool) -> bool {
    let mut after = text[end..].chars();
    match after.next() {
        None => true,
        Some(':') => {
            after_colon
                || !word.bytes().all(|b| b.is_ascii_alphabetic())
                || after.next().is_none_or(char::is_whitespace)
        }
        Some(next) => !next.is_alphanumeric(),
    }
}

/// `.<extension>` of a file name `name` when the extension is one a numbered file keeps
/// ([`Numbering`]); empty otherwise.
pub(super) fn kept_extension(name: &str) -> String {
    let kept = |e: &str| {
        lil_platform::path_text::KEPT_EXTENSIONS
            .iter()
            .chain(MEDIA_EXTENSIONS)
            .any(|k| k.eq_ignore_ascii_case(e))
    };
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && kept(extension) => format!(".{extension}"),
        _ => String::new(),
    }
}

/// `.<extension>` of a model file's name, whatever it is; empty for none.
pub(super) fn extension_of(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, extension))
            if !stem.is_empty()
                && !extension.is_empty()
                && extension.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            format!(".{extension}")
        }
        _ => String::new(),
    }
}

/// The dotted path of a model file's field in "what changed" (`models.<id>`), before its name.
const MODEL_FIELD: &str = "models.";

/// `f` on each model file's name in the entry `entry` with the SHA-256s it names (bare
/// lowercase hex): `finding.json`'s records' `models` and its "what changed" `models.<id>`
/// fields ([`Numbering::number_models`]).
fn each_model(entry: &str, value: &mut Value, f: &mut dyn FnMut(&mut String, &[String])) {
    fn bare(hash: &str) -> String {
        let hash = hash.trim().to_ascii_lowercase();
        hash.strip_prefix("sha256:").unwrap_or(&hash).to_string()
    }
    fn in_changes(changes: Option<&mut Value>, f: &mut dyn FnMut(&mut String, &[String])) {
        let fields = changes
            .and_then(|c| c.get_mut("fields"))
            .and_then(Value::as_array_mut);
        for field in fields.into_iter().flatten() {
            let hashes: Vec<String> = ["was", "now"]
                .iter()
                .filter_map(|k| field.get(*k).and_then(Value::as_str))
                .flat_map(|v| v.split(','))
                .map(bare)
                .filter(|h| !h.is_empty())
                .collect();
            if let Some(Value::String(path)) = field.get_mut("field")
                && let Some(name) = path.strip_prefix(MODEL_FIELD)
            {
                let mut name = name.to_string();
                f(&mut name, &hashes);
                *path = format!("{MODEL_FIELD}{name}");
            }
        }
    }
    if entry != "finding.json" {
        return;
    }
    in_changes(value.get_mut("what_changed"), f);
    let occurrences = value.get_mut("occurrences").and_then(Value::as_array_mut);
    for occurrence in occurrences.into_iter().flatten() {
        let models = occurrence
            .get_mut("record")
            .and_then(|r| r.get_mut("models"))
            .and_then(Value::as_array_mut);
        for model in models.into_iter().flatten() {
            let hashes: Vec<String> = model
                .get("sha256")
                .and_then(Value::as_str)
                .map(bare)
                .filter(|h| !h.is_empty())
                .into_iter()
                .collect();
            if let Some(Value::String(id)) = model.get_mut("id") {
                f(id, &hashes);
            }
        }
        in_changes(occurrence.get_mut("what_changed"), f);
    }
}

/// What the shareable form shows in place of what a crash said.
pub(super) const CRASH_LEFT_OUT: &str = "<crash message left out>";

/// Where the crashes of a `core.bug` finding in `finding.json` happened, each made the location
/// a bundle keeps ([`shared_location`]) in the entry; any other goes through the path rule.
pub(super) fn crash_locations(entries: &mut [(&'static str, Value, bool)]) -> HashSet<String> {
    let mut kept = HashSet::new();
    for (_, value, _) in entries
        .iter_mut()
        .filter(|(name, ..)| *name == "finding.json")
    {
        if value["finding"]["code"] != codes::CORE_BUG.code {
            continue;
        }
        for occurrence in value["occurrences"].as_array_mut().into_iter().flatten() {
            if let Some(Value::String(at)) = occurrence.pointer_mut("/data/location")
                && let Some(shared) = shared_location(at)
            {
                at.clone_from(&shared);
                kept.insert(shared);
            }
        }
    }
    kept
}

/// The log line `line`, when a panic hook wrote it, with its location as a bundle keeps it,
/// and that location; `None` for any other line and any other location.
fn crash_line(line: &str) -> Option<(String, String)> {
    if !line.contains(r#""location":"#) {
        return None;
    }
    let read: Value = serde_json::from_str(line).ok()?;
    let fields = &read["fields"];
    if fields["message"] != "panic" {
        return None;
    }
    let written = fields["location"].as_str()?;
    let shared = shared_location(written)?;
    let key = |at: &str| format!(r#""location":{}"#, Value::from(at));
    Some((line.replacen(&key(written), &key(&shared), 1), shared))
}

/// Where the message of a crash starts in the log line `line`, when the line isn't whole JSON
/// (a write that was cut) and holds one.
fn cut_crash_message(line: &str) -> Option<usize> {
    const BEFORE: [&str; 2] = [r#""panic":""#, "panicked with message "];
    let starts = BEFORE.map(|words| line.find(words).map(|i| i + words.len()));
    let start = starts.into_iter().flatten().min()?;
    let whole = serde_json::from_str::<serde::de::IgnoredAny>(line).is_ok();
    (!whole).then_some(start)
}

/// `text` (JSON, or a log's lines), its replacements `marks`, without what a crash said, which
/// is free text and can quote a prompt or a title: the whole value of a `panic` key (a finding's
/// data, a log line's field), and in any string what a task's end quotes of its panic
/// (`panicked with message "…"`, Tokio's words): there the rest of the string goes, as the path
/// rule may have taken the closing quote. Each is [`CRASH_LEFT_OUT`], marked; a replacement
/// inside it goes with it. In a `log`, a line that isn't whole JSON (a write that was cut)
/// loses everything from where the message starts: its quotes don't say where that ends.
pub(super) fn without_crash_messages(text: &str, mut marks: Vec<Removed>, log: bool) -> Marked {
    /// Tokio's words before the message, as a JSON string holds them.
    const QUOTED: &str = r#"panicked with message \""#;
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        if let Some(start) = log.then(|| cut_crash_message(body)).flatten() {
            spans.push((at + start, at + body.len()));
            at += line.len();
            continue;
        }
        let (mut from, mut is_panic) = (0, None);
        while let Some(open) = line[from..].find('"').map(|i| from + i) {
            let Some(end) = string_end(line, open) else {
                break;
            };
            from = end;
            let (start, close) = (open + 1, end - 1);
            let after = line[end..].trim_start();
            if let Some(rest) = after.strip_prefix(':') {
                is_panic =
                    (&line[start..close] == "panic").then(|| line.len() - rest.trim_start().len());
            } else if is_panic.take() == Some(open) {
                spans.push((at + start, at + close));
            } else if let Some(i) = line[start..close].find(QUOTED) {
                spans.push((at + start + i + QUOTED.len() - 2, at + close));
            }
        }
        at += line.len();
    }
    // Both are in the text's order.
    let mut next = spans.iter().peekable();
    marks.retain(|m| {
        while next.next_if(|(_, end)| *end <= m.start).is_some() {}
        next.peek().is_none_or(|(start, _)| m.start < *start)
    });
    let mut out = String::with_capacity(text.len());
    let mut edits: Vec<Edit> = Vec::new();
    let mut placed: Vec<Removed> = Vec::new();
    let mut copied = 0;
    for (start, end) in spans {
        out.push_str(&text[copied..start]);
        placed.push(Removed {
            kind: kind::CRASH_MESSAGE,
            start: out.len(),
            len: CRASH_LEFT_OUT.len(),
        });
        out.push_str(CRASH_LEFT_OUT);
        edits.push((start, end, CRASH_LEFT_OUT.len()));
        copied = end;
    }
    out.push_str(&text[copied..]);
    move_marks(&mut marks, &edits);
    marks.append(&mut placed);
    marks.sort_by_key(|m| (m.start, m.len));
    Marked { text: out, marks }
}

/// `text` redacted line by line, and then each line's paths left out ([`without_paths`]; a
/// JSON line's strings each on its own, but for where a crash happened, [`crash_line`]), each
/// value replaced marked.
pub(super) fn redact_lines(redactor: &Compiled, text: &str) -> Marked {
    let mut out = Marked {
        text: String::with_capacity(text.len()),
        marks: Vec::new(),
    };
    for line in text.split_inclusive('\n') {
        let (body, end) = match line.strip_suffix('\n') {
            Some(body) => (body, "\n"),
            None => (line, ""),
        };
        let crash = crash_line(body);
        let body = crash.as_ref().map_or(body, |(line, _)| line);
        let keep = crash.iter().map(|(_, at)| at.clone()).collect();
        let (redacted, marks) = redactor.marked(body, Vec::new());
        let json = serde_json::from_str::<serde::de::IgnoredAny>(&redacted).is_ok();
        // A cut crash message goes through the path rule apart from what is before it, or a path
        // in it could take the words that tell where it starts ([`without_crash_messages`]).
        let split = cut_crash_message(&redacted).unwrap_or(0);
        let (before, after): (Vec<_>, Vec<_>) = marks.into_iter().partition(|m| m.start < split);
        let after = after.into_iter().map(|m| Removed {
            start: m.start - split,
            ..m
        });
        for (part, marks) in [
            (&redacted[..split], before),
            (&redacted[split..], after.collect()),
        ] {
            let cut = without_paths(part, json, &keep, marks);
            let at = out.text.len();
            out.marks.extend(cut.marks.into_iter().map(|m| Removed {
                start: at + m.start,
                ..m
            }));
            out.text.push_str(&cut.text);
        }
        out.text.push_str(end);
    }
    out
}

/// `text` (redacted, its replacements `marks`) with each path left out by the path rule the
/// core and the apps share ([`lil_platform::path_text::without_paths_marked`]; the profile
/// folder is already its placeholder), `marks` moved with it and each path that went marked.
/// In a JSON text (`json`), each string's value goes through the rule on its own and is
/// written back as a JSON string, so the JSON stays whole, but for a string that is one of
/// `keep` (a finding's file place, `file:<name>`, which holds a file's name alone:
/// [`Numbering`]); any other text goes through it line by line.
pub(super) fn without_paths(
    text: &str,
    json: bool,
    keep: &HashSet<String>,
    mut marks: Vec<Removed>,
) -> Marked {
    use lil_platform::path_text::without_paths_marked as cut;
    let mut out = String::with_capacity(text.len());
    let mut edits: Vec<Edit> = Vec::new();
    let mut placed: Vec<Removed> = Vec::new();
    // A value's cuts as edits of `text` and marks of `out`: `map_in` takes a byte of the
    // value to `text`, `map_out` one of the cut value to `out` after `out_at`.
    fn record(
        (edits, placed): (&mut Vec<Edit>, &mut Vec<Removed>),
        cuts: &lil_platform::path_text::Cuts,
        out_at: usize,
        map_in: &dyn Fn(usize) -> usize,
        map_out: &dyn Fn(usize) -> usize,
    ) {
        let mut shift = 0isize;
        for &(start, end, len) in &cuts.edits {
            let from = start.saturating_add_signed(shift);
            edits.push((
                map_in(start),
                map_in(end),
                map_out(from + len) - map_out(from),
            ));
            shift += len as isize - (end - start) as isize;
        }
        for r in &cuts.placed {
            placed.push(Removed {
                kind: kind::PATH,
                start: out_at + map_out(r.start),
                len: map_out(r.end) - map_out(r.start),
            });
        }
    }
    if json {
        // Where byte `p` of `s` is in `s` written as a JSON string, after its opening quote.
        let escaped = |s: &str, p: usize| serde_json::to_string(&s[..p]).map_or(p, |t| t.len() - 1);
        let mut rest = text;
        while let Some(open) = rest.find('"') {
            out.push_str(&rest[..open]);
            // The string's end: the next `"` no `\` escapes.
            let body = &rest[open + 1..];
            let mut escaped_now = false;
            let close = body.char_indices().find_map(|(k, c)| {
                let end = c == '"' && !escaped_now;
                escaped_now = c == '\\' && !escaped_now;
                end.then_some(k)
            });
            let Some(close) = close else {
                out.push_str(&rest[open..]);
                rest = "";
                break;
            };
            let token = &rest[open..open + close + 2];
            let token_at = text.len() - rest.len() + open;
            match serde_json::from_str::<String>(token) {
                Ok(value) if !keep.contains(&value) => {
                    let (cut_value, cuts) = cut(&value);
                    if cut_value == value {
                        out.push_str(token);
                    } else {
                        let written = serde_json::to_string(&cut_value).unwrap_or_default();
                        let out_at = out.len();
                        if serde_json::to_string(&value).ok().as_deref() == Some(token) {
                            record(
                                (&mut edits, &mut placed),
                                &cuts,
                                out_at,
                                &|p| token_at + escaped(&value, p),
                                &|p| escaped(&cut_value, p),
                            );
                        } else {
                            // Written otherwise than serde writes it: the string is one edit.
                            edits.push((token_at, token_at + token.len(), written.len()));
                            record(
                                (&mut edits, &mut placed),
                                &lil_platform::path_text::Cuts {
                                    edits: Vec::new(),
                                    placed: cuts.placed.clone(),
                                },
                                out_at,
                                &|p| p,
                                &|p| escaped(&cut_value, p),
                            );
                        }
                        out.push_str(&written);
                    }
                }
                _ => out.push_str(token),
            }
            rest = &rest[open + close + 2..];
        }
        out.push_str(rest);
    } else {
        let mut at = 0;
        for line in text.split_inclusive('\n') {
            let body = line.strip_suffix('\n').unwrap_or(line);
            let (cut_line, cuts) = cut(body);
            let out_at = out.len();
            record(
                (&mut edits, &mut placed),
                &cuts,
                out_at,
                &|p| at + p,
                &|p| p,
            );
            out.push_str(&cut_line);
            out.push_str(&line[body.len()..]);
            at += line.len();
        }
    }
    move_marks(&mut marks, &edits);
    marks.append(&mut placed);
    marks.sort_by_key(|m| (m.start, m.len));
    Marked { text: out, marks }
}
