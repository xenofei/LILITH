//! `lil dev fix-check --range <base>..<head>`: every bug fix carries a regression test and a
//! detector, or a reason there is none (plan DF, PDF-R2). `lil dev merge` and
//! `lil dev merge-flow` run [`check`] on the PR's range (`origin/main..<PR head>`) before they
//! merge, and CI runs the command on every PR.
//!
//! **A bug-fix commit** ([`is_bug_fix`]) is one whose subject's first word (split at
//! whitespace), in any letter case, is `fix`, `fixes` or `fixed`, or whose subject begins, in any
//! letter case, with `fix:` or `fix(<scope>):` (a non-empty scope); or whose message has the
//! line `Fixes: F-<6 lowercase hex digits>`. `Fixture ...` is not a fix. Merge commits (more
//! than one parent) are skipped.
//!
//! **Trailer lines** ([`message_trailers`], `lil_protocol::commit_trailers`, the reading the
//! build's claims share): the four keys `Fixes`, `Regression-test`,
//! `Detector` and `No-detector` are read from every line of the commit message's body shaped
//! `<Key>: <value>` (the key at the line's start, in any letter case), wherever it stands, not
//! only from git's trailer block (the last paragraph): agents' commits end with a
//! `Co-Authored-By` paragraph, and a `Fixes:` line followed by prose still marks a fix.
//!
//! **What a bug fix needs:**
//!
//! - at least one line `Regression-test: <test name>`, and each one names a test this range
//!   adds or changes ([`names_a_changed_test`]): the name (its last `::` segment, for a Rust test
//!   path) appears, not as part of a longer word, on an added line that holds code
//!   ([`code_lines`]: with its comments taken out, not blank and not only attributes) of
//!   `git diff -M -l0 <base>...<head>` (renames detected, so a moved file's unchanged lines aren't
//!   added) in a test file. A test file is one with a `tests` directory in its path, a file named
//!   `tests.rs` (a `#[cfg(test)] mod tests;` module file), a `tst_*.qml`, or a file other than
//!   `.rs` whose name before its last dot ends in `_test` or starts with `test_`
//!   ([`is_test_path`]; `src/test_app.rs` and the like are production code); in any other `.rs`
//!   file, an added line after the `#[cfg(test)]` that opens a `mod ... {` counts
//!   ([`cfg_test_start`]: clippy keeps the test module last);
//!   or, in any `.rs` file, an added or removed line of that diff that holds code falls inside a
//!   test function of that name at the head ([`test_spans`]: from its `#[test]` or
//!   `#[tokio::test]` attribute to its closing brace), so an edit inside a test's body counts
//!   though its name line is unchanged; a blank line, a comment or an attribute alone changes
//!   no test, so an added `#[ignore]` never counts. A `.rs` file's lines are judged in its
//!   text, so a block comment's inner lines are comment: an added line at the head, a removed
//!   line in its old blob; a file with no text at the head contributes no test. A `.qml` or
//!   `.js` file's added lines are judged in its text too (its comments are Rust's), and in a
//!   `.py` file a line that starts with `#` is a comment.
//!   A Rust test, or a `test_<name>` of a `tst_*.qml`, in a changed file counts only when no
//!   test of that name had the same body before the range, whatever file it stood in
//!   ([`super::test_compare`]): one that only moved to another file is no test this range adds
//!   or changes;
//! - at least one line `Detector: <id>` or `No-detector: <reason>`; each detector id is one of
//!   [`DETECTORS`], and each reason is non-empty.
//!
//! Every git command the check runs has `GIT_OPTIONAL_LOCKS=0` and `--no-optional-locks`: a
//! check never takes a git lock (plan DF's Global Constraints).

use super::guard::escape_controls;
use super::test_compare::{TestFn, Tests, changed_tests};
use anyhow::{Context, Result, bail};
use lil_protocol::commit_trailers::is_finding_id;
pub use lil_protocol::commit_trailers::message_trailers;
use lil_protocol::diagnostics_ids::DETECTORS;
use std::collections::HashMap;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

/// One commit of the range, as git reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub sha: String,
    /// How many parents it has: a merge commit has more than one.
    pub parents: usize,
    pub subject: String,
    /// The message's trailer lines of the four keys ([`message_trailers`]), `(key, value)`.
    pub trailers: Vec<(String, String)>,
}

/// A bug-fix commit that lacks something, and what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub sha: String,
    pub subject: String,
    /// One plain phrase per thing it lacks.
    pub lacks: Vec<String>,
}

impl Failure {
    /// `<short sha> <subject>: <what it lacks>; <...>`, control characters escaped.
    pub fn line(&self) -> String {
        format!(
            "{} {}: {}",
            self.sha.get(..7).unwrap_or(&self.sha),
            escape_controls(&self.subject),
            escape_controls(&self.lacks.join("; "))
        )
    }
}

/// Whether a commit with this subject and these trailers is a bug fix (see the module doc).
pub fn is_bug_fix(subject: &str, trailers: &[(String, String)]) -> bool {
    let lower = subject.trim_start().to_ascii_lowercase();
    let first = lower.split_whitespace().next().unwrap_or("");
    let conventional = lower.starts_with("fix:")
        || lower
            .strip_prefix("fix(")
            .and_then(|rest| rest.split_once("):"))
            .is_some_and(|(scope, _)| !scope.is_empty() && !scope.contains(')'));
    matches!(first, "fix" | "fixes" | "fixed")
        || conventional
        || values(trailers, "Fixes").any(is_finding_id)
}

/// The values of the trailers named `key` (in any letter case).
fn values<'t>(trailers: &'t [(String, String)], key: &'t str) -> impl Iterator<Item = &'t str> {
    trailers
        .iter()
        .filter(move |(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_str())
}

/// Whether `path` (repo-relative, `/`-separated) is a test file (see the module doc).
pub fn is_test_path(path: &str) -> bool {
    let mut parts: Vec<&str> = path.split('/').collect();
    let name = parts.pop().unwrap_or("");
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    parts.contains(&"tests")
        || name == "tests.rs"
        || (name.starts_with("tst_") && ext == "qml")
        || (ext != "rs" && (stem.ends_with("_test") || stem.starts_with("test_")))
}

/// The 1-based line of the `#[cfg(test)]` that opens a test module (`mod <name> {`, after any
/// other attributes, comments or blank lines, with any visibility), in a Rust file's text.
pub fn cfg_test_start(text: &str) -> Option<usize> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    lines.iter().enumerate().find_map(|(i, line)| {
        if *line != "#[cfg(test)]" {
            return None;
        }
        let item = lines[i + 1..]
            .iter()
            .find(|l| !l.is_empty() && !l.starts_with("#[") && !l.starts_with("//"))?;
        let item = match item.strip_prefix("pub") {
            Some(rest) if rest.starts_with('(') => rest.split_once(')').map_or(rest, |(_, r)| r),
            Some(rest) => rest,
            None => item,
        };
        (item.trim_start().starts_with("mod ") && item.ends_with('{')).then_some(i + 1)
    })
}

/// One file's changes in a diff: its added lines, `(line number in the new file, text)`, its
/// removed lines, `(the new-file line it was removed after (0: before line 1), its line number
/// in the old file, text)`, and the old file's blob (from `--full-index`), when it had one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedFile {
    pub path: String,
    pub lines: Vec<(usize, String)>,
    pub removed: Vec<(usize, usize, String)>,
    pub old_blob: Option<String>,
}

/// The changes of a `git diff --full-index --unified=0 --src-prefix=a/ --dst-prefix=b/`, by
/// file (a deleted file has none: nothing of it is at the head).
pub fn added_lines(diff: &str) -> Vec<AddedFile> {
    let mut files: Vec<AddedFile> = Vec::new();
    // The current file (`None` for a deletion) and the next new-file and old-file line numbers.
    let mut current: Option<AddedFile> = None;
    let mut next: usize = 0;
    let mut old_next: usize = 0;
    let mut in_hunk = false;
    // The old blob of the file whose header is being read (`index <old>..<new>`).
    let mut old_blob: Option<String> = None;
    // The new-file line the current hunk's removed lines stood after.
    let mut gap = 0;
    let flush = |f: Option<AddedFile>, files: &mut Vec<AddedFile>| {
        if let Some(f) = f.filter(|f| !f.lines.is_empty() || !f.removed.is_empty()) {
            files.push(f);
        }
    };
    for line in diff.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.starts_with("diff --git ") {
            flush(current.take(), &mut files);
            in_hunk = false;
            old_blob = None;
        } else if !in_hunk && let Some(ids) = line.strip_prefix("index ") {
            old_blob = ids
                .split("..")
                .next()
                .filter(|id| !id.is_empty() && !id.bytes().all(|b| b == b'0'))
                .map(str::to_string);
        } else if !in_hunk && let Some(target) = line.strip_prefix("+++ ") {
            let target = target.trim_end_matches('\t').trim_matches('"');
            current = target.strip_prefix("b/").map(|path| AddedFile {
                path: path.to_string(),
                lines: Vec::new(),
                removed: Vec::new(),
                old_blob: old_blob.take(),
            });
        } else if let Some(header) = line.strip_prefix("@@ ") {
            // Removed lines are numbered from a.
            old_next = header
                .split_whitespace()
                .find_map(|w| w.strip_prefix('-'))
                .and_then(|w| w.split(',').next())
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
            // `@@ -a[,b] +c[,d] @@`: added lines are numbered from c; with d = 0 nothing is
            // added and c is the line the removed ones stood after, else they stood before c.
            let new = header.split_whitespace().find_map(|w| w.strip_prefix('+'));
            let mut parts = new.unwrap_or("").split(',');
            next = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
            let count: usize = parts.next().and_then(|n| n.parse().ok()).unwrap_or(1);
            gap = if count == 0 {
                next
            } else {
                next.saturating_sub(1)
            };
            in_hunk = true;
        } else if in_hunk && let Some(text) = line.strip_prefix('-') {
            if let Some(f) = current.as_mut() {
                f.removed.push((gap, old_next, text.to_string()));
            }
            old_next += 1;
        } else if in_hunk && let Some(text) = line.strip_prefix('+') {
            if let Some(f) = current.as_mut() {
                f.lines.push((next, text.to_string()));
            }
            next += 1;
        } else if in_hunk && line.starts_with(' ') {
            next += 1;
        }
    }
    flush(current.take(), &mut files);
    files
}

/// Whether `name` appears in `line`, not as part of a longer word.
fn has_name(line: &str, name: &str) -> bool {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    line.match_indices(name).any(|(at, _)| {
        !word(line[..at].chars().next_back()) && !word(line[at + name.len()..].chars().next())
    })
}

/// What a character of Rust source is part of ([`lex`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Lexed {
    Code,
    /// A string or character literal, its quotes included.
    Literal,
    /// A `//` or `/* … */` comment.
    Comment,
}

/// Each character of a Rust file's text and what it is part of: a string (`"…"` with escapes,
/// raw `r"…"` / `r#"…"#` with any number of `#`, and the byte forms of both) or a character
/// literal (`'{'`, `'\''`, `'\u{7b}'`, not a lifetime such as `'a`) is a literal; a `//` comment
/// or a `/* … */` comment (nested) is a comment; the rest is code.
pub(super) fn lex(text: &str) -> Vec<(char, Lexed)> {
    let c: Vec<char> = text.chars().collect();
    let mut kinds = vec![Lexed::Code; c.len()];
    let at = |i: usize| c.get(i).copied();
    let ident = |ch: Option<char>| ch.is_some_and(|ch| ch.is_alphanumeric() || ch == '_');
    let mut i = 0;
    while i < c.len() {
        let from = i;
        let prefixed = !ident(i.checked_sub(1).and_then(at));
        let kind = match (c[i], at(i + 1)) {
            ('/', Some('/')) => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
                Lexed::Comment
            }
            ('/', Some('*')) => {
                let mut depth = 0;
                loop {
                    match (at(i), at(i + 1)) {
                        (None, _) => break,
                        (Some('/'), Some('*')) => {
                            depth += 1;
                            i += 2;
                        }
                        (Some('*'), Some('/')) => {
                            depth -= 1;
                            i += 2;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => i += 1,
                    }
                }
                Lexed::Comment
            }
            // A raw string, `r"`, `r#"`, `br##"` and so on (not a raw identifier like `r#fn`).
            ('r' | 'b', _)
                if prefixed && {
                    let r = if c[i] == 'b' { i + 1 } else { i };
                    at(r) == Some('r') && {
                        let hashes = (r + 1..c.len()).take_while(|&k| c[k] == '#').count();
                        at(r + 1 + hashes) == Some('"')
                    }
                } =>
            {
                let r = if c[i] == 'b' { i + 1 } else { i };
                let hashes = (r + 1..c.len()).take_while(|&k| c[k] == '#').count();
                i = r + 2 + hashes;
                while i < c.len() {
                    if c[i] == '"' && (1..=hashes).all(|k| at(i + k) == Some('#')) {
                        i += 1 + hashes;
                        break;
                    }
                    i += 1;
                }
                Lexed::Literal
            }
            // A byte string or byte character: the same as their plain forms after the `b`.
            ('b', Some('"' | '\'')) if prefixed => {
                i += 1;
                continue;
            }
            ('"', _) => {
                i += 1;
                while i < c.len() && c[i] != '"' {
                    i += if c[i] == '\\' { 2 } else { 1 };
                }
                i += 1;
                Lexed::Literal
            }
            // `'\…'`, or one character and its closing quote; anything else is a lifetime or a
            // label.
            ('\'', Some('\\')) => {
                // The quote, the backslash and the escaped character, then up to the close.
                i += 3;
                while i < c.len() && c[i] != '\'' && c[i] != '\n' {
                    i += if c[i] == '\\' { 2 } else { 1 };
                }
                i += 1;
                Lexed::Literal
            }
            ('\'', Some(_)) if at(i + 2) == Some('\'') => {
                i += 3;
                Lexed::Literal
            }
            _ => {
                i += 1;
                continue;
            }
        };
        let to = i.min(c.len());
        kinds[from..to].fill(kind);
        i = to;
    }
    c.into_iter().zip(kinds).collect()
}

/// The braces of a Rust file's text that are code ([`lex`]), `(0-based line, opens)`.
fn code_braces(text: &str) -> Vec<(usize, bool)> {
    let mut braces = Vec::new();
    let mut line = 0;
    for (ch, kind) in lex(text) {
        match ch {
            '\n' => line += 1,
            '{' | '}' if kind == Lexed::Code => braces.push((line, ch == '{')),
            _ => {}
        }
    }
    braces
}

/// For each line of a Rust file's text, whether it holds code: with its comments and its
/// attributes taken out, something is left. Comments and literals come from [`lex`] (a
/// comment's inner lines are comment, a `//` inside a string is not); an attribute runs from a
/// `#[` or `#![` in code to its matching `]`, its brackets counted only in code, over as many
/// lines as it takes. A line with code after an attribute's `]` holds code.
pub fn code_lines(text: &str) -> Vec<bool> {
    let lexed = lex(text);
    let code = |k: usize, ch: char| lexed.get(k) == Some(&(ch, Lexed::Code));
    let mut lines = Vec::new();
    let mut kept = false;
    // The bracket depth inside an attribute; 0 outside one.
    let mut depth = 0usize;
    let mut k = 0;
    while k < lexed.len() {
        let (ch, kind) = lexed[k];
        k += 1;
        if ch == '\n' {
            lines.push(kept);
            kept = false;
        } else if kind == Lexed::Comment {
        } else if depth > 0 {
            if kind == Lexed::Code {
                match ch {
                    '[' => depth += 1,
                    ']' => depth -= 1,
                    _ => {}
                }
            }
        } else if ch == '#' && kind == Lexed::Code {
            let open = if code(k, '!') { k + 1 } else { k };
            if code(open, '[') {
                depth = 1;
                k = open + 1;
            } else {
                kept = true;
            }
        } else if !ch.is_whitespace() {
            kept = true;
        }
    }
    if !text.is_empty() && !text.ends_with('\n') {
        lines.push(kept);
    }
    lines
}

/// The test functions of a Rust file's text: `(name, first line, last line)`, 1-based, from the
/// `#[test]` or `#[tokio::test]` attribute (in code, not in a comment or a string) to the brace
/// that closes the function, counting only the braces that are code ([`code_braces`]).
pub fn test_spans(text: &str) -> Vec<(String, usize, usize)> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let code = code_lines(text);
    let braces = code_braces(text);
    // Whether each line's first non-blank character is code ([`lex`]): a `#[test]` in a comment
    // or a string opens no span.
    let mut starts_in_code = Vec::new();
    let mut first: Option<bool> = None;
    for (ch, kind) in lex(text) {
        if ch == '\n' {
            starts_in_code.push(first.take().unwrap_or(false));
        } else if first.is_none() && !ch.is_whitespace() {
            first = Some(kind == Lexed::Code);
        }
    }
    starts_in_code.push(first.unwrap_or(false));
    let is_ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut spans = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if !((lines[i].starts_with("#[test]") || lines[i].starts_with("#[tokio::test"))
            && starts_in_code[i])
        {
            i += 1;
            continue;
        }
        let start = i + 1;
        // The declaration: the first line from the attribute's own that holds code
        // (`#[test] fn a() {}` on one line), past other attributes, however many lines each
        // takes, and comments.
        let Some(f) = (i..lines.len()).find(|&j| code.get(j).copied().unwrap_or(false)) else {
            break;
        };
        let name: String = lines[f]
            .split_once("fn ")
            .map(|(_, rest)| rest.chars().take_while(|&c| is_ident(c)).collect())
            .unwrap_or_default();
        let mut depth = 0usize;
        let end = braces
            .iter()
            .filter(|(l, _)| *l >= f)
            .find_map(|&(l, opens)| {
                if opens {
                    depth += 1;
                    None
                } else {
                    depth = depth.saturating_sub(1);
                    (depth == 0).then_some(l + 1)
                }
            });
        let Some(end) = end else { break };
        if !name.is_empty() {
            spans.push((name, start, end));
        }
        i = end;
    }
    spans
}

/// Whether one line, read alone, holds code ([`code_lines`]): not blank, not only a comment,
/// not only attributes. A line read in its file's text is judged there instead, where a
/// comment's inner lines are known.
pub fn is_code_line(text: &str) -> bool {
    code_lines(text).first().copied().unwrap_or(false)
}

/// Whether the lines of the file `path` are judged in its text ([`code_lines`]): Rust, and QML
/// and JavaScript, whose comments are Rust's.
fn judged_in_text(path: &str) -> bool {
    [".rs", ".qml", ".js"].iter().any(|e| path.ends_with(e))
}

/// Whether `name` (its last `::` segment) is a test the range adds or changes. One that is among
/// `tests` ([`changed_tests`], before and after) at the head is when no test of that name had the
/// same body before. Any other name is when it appears on an added test line of `files` that holds
/// code, or an added or removed line of a `.rs` file that holds code falls inside a test
/// function of that name at the head ([`test_spans`]). A `.rs` file's lines are judged in its
/// text ([`code_lines`]): an added line in the head's, a removed line in its old blob's, and so
/// are a `.qml` or `.js` file's added lines ([`judged_in_text`]); other lines, or a file with no
/// text there, line by line ([`is_code_line`]; in a `.py` file, not a `#` line). `text_of` gives a git
/// object's text (`<head>:<path>` or a blob id), `None` when git has no such object.
pub(super) fn names_a_changed_test(
    name: &str,
    files: &[AddedFile],
    tests: &(Tests, Tests),
    head: &str,
    text_of: &mut dyn FnMut(&str) -> Result<Option<String>>,
) -> Result<bool> {
    let name = name.rsplit("::").next().unwrap_or("").trim();
    if name.is_empty() {
        return Ok(false);
    }
    let (old, new) = tests;
    let mut at_head = new.found.iter().filter(|t| t.name == name).peekable();
    if at_head.peek().is_some() {
        return Ok(at_head.any(|t| {
            let same = |o: &TestFn| o.name == t.name && o.body == t.body;
            !old.found.iter().any(same)
        }));
    }
    let judged = |code: &[bool], n: usize, text: &str| {
        n.checked_sub(1)
            .and_then(|i| code.get(i).copied())
            .unwrap_or_else(|| is_code_line(text))
    };
    for f in files {
        let python = f.path.ends_with(".py");
        let head_text = if judged_in_text(&f.path) {
            text_of(&format!("{head}:{}", f.path))?
        } else {
            None
        };
        let head_code = head_text.as_deref().map(code_lines).unwrap_or_default();
        let added_code = |n: usize, text: &str| {
            judged(&head_code, n, text) && !(python && text.trim_start().starts_with('#'))
        };
        let head_text = head_text.filter(|_| f.path.ends_with(".rs"));
        let hits: Vec<usize> = f
            .lines
            .iter()
            .filter(|(n, text)| has_name(text, name) && added_code(*n, text))
            .map(|(n, _)| *n)
            .collect();
        if !hits.is_empty() {
            if is_test_path(&f.path) {
                return Ok(true);
            }
            if let Some(start) = head_text.as_deref().and_then(cfg_test_start)
                && hits.iter().any(|&n| n > start)
            {
                return Ok(true);
            }
        }
        let Some(text) = head_text.as_deref() else {
            continue;
        };
        let spans = test_spans(text);
        let spans: Vec<_> = spans.iter().filter(|(n, _, _)| n == name).collect();
        if spans.is_empty() {
            continue;
        }
        let old_code = match &f.old_blob {
            Some(blob) if !f.removed.is_empty() => text_of(blob)?
                .as_deref()
                .map(code_lines)
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        for &&(_, first, last) in &spans {
            let added = f
                .lines
                .iter()
                .any(|(n, text)| (first..=last).contains(n) && added_code(*n, text));
            // Lines removed between `after` and `after + 1`, both inside the function.
            let removed = f.removed.iter().any(|(after, old, text)| {
                *after >= first && *after < last && judged(&old_code, *old, text)
            });
            if added || removed {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The bug-fix commits of `commits` that lack something. `names_test` says whether a
/// `Regression-test` value names a test the range adds or changes.
pub fn judge(
    commits: &[Commit],
    names_test: &mut dyn FnMut(&str) -> Result<bool>,
) -> Result<Vec<Failure>> {
    let mut failures = Vec::new();
    for c in commits {
        if c.parents > 1 || !is_bug_fix(&c.subject, &c.trailers) {
            continue;
        }
        let mut lacks = Vec::new();
        let tests: Vec<&str> = values(&c.trailers, "Regression-test").collect();
        if tests.is_empty() {
            lacks.push("no line `Regression-test: <test name>`".to_string());
        }
        for t in tests {
            if !names_test(t)? {
                lacks.push(format!(
                    "`Regression-test: {t}` names no test this range adds or changes"
                ));
            }
        }
        let detectors: Vec<&str> = values(&c.trailers, "Detector").collect();
        let reasons: Vec<&str> = values(&c.trailers, "No-detector").collect();
        if detectors.is_empty() && reasons.is_empty() {
            lacks.push("no line `Detector: <id>` or `No-detector: <reason>`".to_string());
        }
        for d in detectors {
            if !DETECTORS.contains(&d) {
                lacks.push(format!(
                    "`Detector: {d}` is not a known detector ({})",
                    DETECTORS.join(", ")
                ));
            }
        }
        if reasons.iter().any(|r| r.is_empty()) {
            lacks.push("`No-detector:` gives no reason".to_string());
        }
        if !lacks.is_empty() {
            failures.push(Failure {
                sha: c.sha.clone(),
                subject: c.subject.clone(),
                lacks,
            });
        }
    }
    Ok(failures)
}

/// `git` in `repo`, without optional locks.
fn git_command(repo: &Path, args: &[&str]) -> Command {
    let mut cmd = super::root::git_command();
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(repo)
        .args(["-c", "core.quotepath=off"])
        .args(args);
    cmd
}

pub(super) fn git(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = git_command(repo, args)
        .output()
        .context("could not run git")?;
    if !out.status.success() {
        let what = args.first().copied().unwrap_or("");
        let err = String::from_utf8_lossy(&out.stderr);
        match err.trim() {
            "" => bail!("git {what} failed"),
            err => bail!("git {what} failed: {err}"),
        }
    }
    Ok(out.stdout)
}

/// `<base>..<head>` into its two sides; `a...b` and empty sides are refused.
pub fn parse_range(spec: &str) -> Result<(&str, &str)> {
    match spec.split_once("..") {
        Some((base, head)) if !spec.contains("...") && !base.is_empty() && !head.is_empty() => {
            Ok((base, head))
        }
        _ => bail!(
            "`{}`: give a range as <base>..<head>",
            escape_controls(spec)
        ),
    }
}

/// `rev` pinned to its commit's SHA. A revision starting with `-` is refused.
fn resolve(repo: &Path, rev: &str) -> Result<String> {
    if rev.is_empty() || rev.starts_with('-') {
        bail!("invalid revision `{}`", escape_controls(rev));
    }
    let out = git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{rev}^{{commit}}"),
        ],
    )
    .with_context(|| format!("unknown revision `{}`", escape_controls(rev)))?;
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

/// The commits reachable from `head` and not from `base` (both SHAs), newest first.
fn commits(repo: &Path, base: &str, head: &str) -> Result<Vec<Commit>> {
    let out = git(
        repo,
        &[
            "log",
            "--no-color",
            "--no-show-signature",
            "--no-notes",
            "--encoding=UTF-8",
            "-z",
            "--format=%H%x1f%P%x1f%s%x1f%b",
            head,
            &format!("^{base}"),
            "--",
        ],
    )?;
    String::from_utf8_lossy(&out)
        .split('\0')
        .filter(|r| !r.trim().is_empty())
        .map(|record| {
            let mut parts = record.trim_start_matches('\n').splitn(4, '\x1f');
            let (Some(sha), Some(parents), Some(subject), Some(body)) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                bail!("git log: unexpected record `{}`", escape_controls(record));
            };
            Ok(Commit {
                sha: sha.to_string(),
                parents: parents.split_whitespace().count(),
                subject: subject.to_string(),
                trailers: message_trailers(body),
            })
        })
        .collect()
}

/// The failing bug-fix commits of `base..head` in `repo`. The regression tests are looked for in
/// `git diff <base>...<head>` (from the merge base), read only when the range has a bug fix.
pub fn check(repo: &Path, base: &str, head: &str) -> Result<Vec<Failure>> {
    let base = resolve(repo, base)?;
    let head = resolve(repo, head)?;
    let commits = commits(repo, &base, &head)?;
    // The diff, the texts of each file it changes that is judged in its text (at the head, and
    // its old blob when lines were removed), and the changed files' tests, read once.
    let mut read: Option<(Vec<AddedFile>, Texts, (Tests, Tests))> = None;
    judge(&commits, &mut |name| {
        if read.is_none() {
            let out = git(
                repo,
                &[
                    "diff",
                    "--no-color",
                    "--no-ext-diff",
                    "--no-textconv",
                    "-M",
                    "-l0",
                    "--full-index",
                    "--unified=0",
                    "--src-prefix=a/",
                    "--dst-prefix=b/",
                    &format!("{base}...{head}"),
                    "--",
                ],
            )?;
            let files = added_lines(&String::from_utf8_lossy(&out));
            let mut objects = Vec::new();
            for f in files.iter().filter(|f| judged_in_text(&f.path)) {
                objects.push(format!("{head}:{}", f.path));
                if let Some(blob) = f.old_blob.as_ref().filter(|_| !f.removed.is_empty()) {
                    objects.push(blob.clone());
                }
            }
            let texts = texts_at(repo, &objects)?;
            read = Some((files, texts, changed_tests(repo, &base, &head)?));
        }
        let Some((files, texts, tests)) = read.as_ref() else {
            bail!("the range's diff wasn't read");
        };
        names_a_changed_test(name, files, tests, &head, &mut |object| {
            texts
                .get(object)
                .cloned()
                .with_context(|| format!("`{}` wasn't read", escape_controls(object)))
        })
    })
}

/// Git objects' texts by name ([`texts_at`]).
pub(super) type Texts = HashMap<String, Option<String>>;

/// The text of each of `objects` (`<rev>:<path>` or a blob id), read by one
/// `git cat-file --batch`: `None` for one git answers `missing` (no such file there).
pub(super) fn texts_at(repo: &Path, objects: &[String]) -> Result<Texts> {
    let mut texts = HashMap::new();
    if objects.is_empty() {
        return Ok(texts);
    }
    let mut child = git_command(repo, &["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("could not run git")?;
    let input: String = objects.iter().map(|o| format!("{o}\n")).collect();
    let mut stdin = child.stdin.take().context("git cat-file has no input")?;
    // Written beside the read, so neither side waits on a full pipe.
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let out = child.wait_with_output().context("could not run git")?;
    writer
        .join()
        .map_err(|_| anyhow::anyhow!("the input to git cat-file failed"))?
        .context("could not write to git cat-file")?;
    if !out.status.success() {
        bail!(
            "git cat-file failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    // Each answer: `<oid> blob <size>\n<size bytes>\n`, or `<object> missing\n`.
    let mut rest = &out.stdout[..];
    for object in objects {
        let end = rest
            .iter()
            .position(|&b| b == b'\n')
            .context("git cat-file answered short")?;
        let header = String::from_utf8_lossy(&rest[..end]).into_owned();
        rest = &rest[end + 1..];
        if header.ends_with(" missing") {
            texts.insert(object.clone(), None);
            continue;
        }
        let size: usize = match header.split(' ').collect::<Vec<_>>()[..] {
            [_, "blob", size] => size.parse().context("git cat-file: a size")?,
            _ => bail!(
                "git cat-file: no text for `{}`: {}",
                escape_controls(object),
                escape_controls(&header)
            ),
        };
        let body = rest.get(..size).context("git cat-file answered short")?;
        texts.insert(
            object.clone(),
            Some(String::from_utf8_lossy(body).into_owned()),
        );
        rest = rest.get(size + 1..).unwrap_or_default();
    }
    Ok(texts)
}

/// What a bug fix needs, said after the failing commits.
pub const NEEDS: &str = "A bug fix (a subject starting with fix, fixes or fixed, fix: or fix(<scope>):, or a line `Fixes: F-<id>` in its message) has in its commit message a line `Regression-test: <test name>`, naming a test this range adds or changes, and a line `Detector: <id>` or `No-detector: <reason>`. Amend or reword those commits to add them.";

/// `lil dev fix-check --range <base>..<head>`: exit 0 when every bug fix carries what it needs,
/// 1 listing each one that doesn't, and 2 when the check couldn't run.
pub fn run(range: &str) -> i32 {
    let checked = super::root::repo_root()
        .map_err(anyhow::Error::msg)
        .and_then(|repo| {
            let (base, head) = parse_range(range)?;
            check(&repo, base, head)
        });
    match checked {
        Err(e) => {
            eprintln!(
                "lil dev fix-check: couldn't check, so nothing is passed: {}",
                super::merge::one_line(&format!("{e:#}"))
            );
            2
        }
        Ok(found) if found.is_empty() => {
            println!(
                "Bug-fix check (QA-122): every bug fix in {} carries its regression test and detector.",
                escape_controls(range)
            );
            0
        }
        Ok(found) => {
            for f in &found {
                println!("{}", f.line());
            }
            println!(
                "Bug-fix check (QA-122): {} bug-fix commit(s) in {} lack what they need. {NEEDS}",
                found.len(),
                escape_controls(range)
            );
            1
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    fn trailers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn commit(sha: &str, subject: &str, t: &[(&str, &str)]) -> Commit {
        Commit {
            sha: sha.into(),
            parents: 1,
            subject: subject.into(),
            trailers: trailers(t),
        }
    }

    #[test]
    fn bug_fix_subjects_and_the_fixes_trailer() {
        for s in [
            "Fix the queue stall",
            "fixes a crash",
            "FIXED the log cap",
            "fix: the queue stall",
            "Fix(core): the queue stall",
            "fix(lil-cli): x",
        ] {
            assert!(is_bug_fix(s, &[]), "{s}");
        }
        for s in [
            "Fixture for the queue",
            "Prefix the names",
            "Add a fix for x",
            "fixup! x",
            "fix(): x",
            "Revert \"Fix the stall\"",
            "",
        ] {
            assert!(!is_bug_fix(s, &[]), "{s}");
        }
        let add = "Add the queue";
        assert!(is_bug_fix(add, &trailers(&[("Fixes", "F-0a1b2c")])));
        assert!(is_bug_fix(add, &trailers(&[("fixes", "F-0a1b2c")])));
        for v in ["F-0A1B2C", "F-0a1b2", "F-0a1b2c3", "#12", "F-0a1b2g", ""] {
            assert!(!is_bug_fix(add, &trailers(&[("Fixes", v)])), "{v}");
        }
        assert!(!is_bug_fix(add, &trailers(&[("Refs", "F-0a1b2c")])));
    }

    /// Controller ruling: the four keys are read from trailer-shaped lines anywhere in the body,
    /// not only git's last-paragraph trailer block.
    #[test]
    fn trailer_lines_are_read_anywhere_in_the_body() {
        let body = "The stall came back.\n\nRegression-test: stall_is_caught\ndetector: job_held\n\nCo-Authored-By: Someone <x@test.invalid>\n";
        assert_eq!(
            message_trailers(body),
            trailers(&[
                ("Regression-test", "stall_is_caught"),
                ("Detector", "job_held")
            ])
        );
        let prose =
            "Fixes: F-0a1b2c\nThe queue held a job after a resume, so it now\nreleases it.\n";
        assert_eq!(message_trailers(prose), trailers(&[("Fixes", "F-0a1b2c")]));
        assert!(is_bug_fix("Tidy the queue", &message_trailers(prose)));
        assert_eq!(
            message_trailers("No-detector:\n"),
            trailers(&[("No-detector", "")])
        );
        // Only the four keys, at a line's start.
        assert_eq!(
            message_trailers("  Fixes: F-0a1b2c\nRefs: F-0a1b2c\nSee Fixes: F-0a1b2c\n"),
            vec![]
        );
    }

    #[test]
    fn test_paths() {
        for p in [
            "crates/lil-core/tests/queue.rs",
            "tests/qml/tst_panel.qml",
            "apps/image/qml/tst_panel.qml",
            "tools/queue_test.py",
            "tools/test_queue.py",
            "src/queue_test.cpp",
            "crates/lil-core/src/tests.rs",
            "crates/lil-core/src/tools/tests.rs",
            "crates/lil-core/src/watch/tests.rs",
        ] {
            assert!(is_test_path(p), "{p}");
        }
        for p in [
            "crates/lil-core/src/queue.rs",
            "tests",
            "apps/image/qml/Panel.qml",
            "apps/image/qml/tst_panel.js",
            "src/attest.rs",
            "src/latest_test_data.json.bak",
            // Production Rust files named like tests.
            "crates/lil-cli/src/dev/test_real.rs",
            "crates/lil-testkit/src/test_app.rs",
            "crates/lil-core/src/tools/test_tools.rs",
            "crates/x/src/queue_test.rs",
        ] {
            assert!(!is_test_path(p), "{p}");
        }
    }

    #[test]
    fn the_test_module_starts_at_its_cfg_test() {
        let src = "pub mod a;\n#[cfg(test)]\npub mod fake;\n\nfn run() {}\n\n#[cfg(test)]\n#[allow(x)]\n// the tests\nmod tests {\n    fn t() {}\n}\n";
        assert_eq!(cfg_test_start(src), Some(7));
        assert_eq!(
            cfg_test_start("#[cfg(test)]\npub(crate) mod tests {\n}\n"),
            Some(1)
        );
        assert_eq!(cfg_test_start("#[cfg(test)]\nmod fake;\nfn x() {}\n"), None);
        assert_eq!(cfg_test_start("fn x() {}\n"), None);
    }

    const DIFF: &str = "diff --git a/src/q.rs b/src/q.rs\n\
index 1..2 100644\n\
--- a/src/q.rs\n\
+++ b/src/q.rs\n\
@@ -3,0 +4,2 @@ fn a() {}\n\
+fn stall() {}\n\
+// stall_is_caught\n\
@@ -10 +12 @@ mod tests {\n\
-    fn old() {}\n\
+    fn stall_is_caught() {}\r\n\
diff --git a/tests/x.rs b/tests/x.rs\n\
new file mode 100644\n\
--- /dev/null\n\
+++ b/tests/x.rs\n\
@@ -0,0 +1 @@\n\
+fn queue_resumes() {}\n\
\\ No newline at end of file\n\
diff --git a/gone.rs b/gone.rs\n\
deleted file mode 100644\n\
--- a/gone.rs\n\
+++ /dev/null\n\
@@ -1 +0,0 @@\n\
-fn removed_test() {}\n";

    #[test]
    fn a_path_with_a_space_loses_gits_trailing_tab() {
        let diff = "diff --git a/tests/a b.rs b/tests/a b.rs\n--- a/tests/a b.rs\t\n+++ b/tests/a b.rs\t\n@@ -1 +1 @@\n-x\n+fn spaced() {}\n";
        assert_eq!(
            added_lines(diff),
            vec![AddedFile {
                path: "tests/a b.rs".into(),
                lines: vec![(1, "fn spaced() {}".into())],
                removed: vec![(0, 1, "x".into())],
                old_blob: None,
            }]
        );
    }

    #[test]
    fn added_lines_are_read_with_their_new_line_numbers() {
        assert_eq!(
            added_lines(DIFF),
            vec![
                AddedFile {
                    path: "src/q.rs".into(),
                    lines: vec![
                        (4, "fn stall() {}".into()),
                        (5, "// stall_is_caught".into()),
                        (12, "    fn stall_is_caught() {}".into()),
                    ],
                    removed: vec![(11, 10, "    fn old() {}".into())],
                    old_blob: Some("1".into()),
                },
                AddedFile {
                    path: "tests/x.rs".into(),
                    lines: vec![(1, "fn queue_resumes() {}".into())],
                    removed: vec![],
                    old_blob: None,
                },
            ]
        );
    }

    #[test]
    fn a_regression_test_is_a_name_on_an_added_test_line() {
        let files = added_lines(DIFF);
        // src/q.rs at head: its test module opens on line 10.
        let src = format!("{}#[cfg(test)]\nmod tests {{\n", "x\n".repeat(9));
        let mut asked = Vec::new();
        let mut text_of = |object: &str| -> Result<Option<String>> {
            asked.push(object.to_string());
            Ok(Some(src.clone()))
        };
        let none = Default::default();
        let mut names =
            |n: &str| names_a_changed_test(n, &files, &none, "h", &mut text_of).unwrap();
        // In tests/: a test file by its path.
        assert!(names("queue_resumes"));
        // A Rust test path: its last segment.
        assert!(names("x::queue_resumes"));
        // After the test module's #[cfg(test)] (line 12 > 10).
        assert!(names("stall_is_caught"));
        assert!(names("q::tests::stall_is_caught"));
        // Only before it (line 4), or only removed, or part of a longer word: no.
        assert!(!names("stall"));
        assert!(!names("removed_test"));
        assert!(!names("queue"));
        assert!(!names(""));
        assert!(!names("nowhere"));
        // Texts are read only for the .rs files the diff changes (at the head, and the old blob
        // of the one with removed lines), never the deleted one.
        assert!(
            asked
                .iter()
                .all(|o| o == "h:src/q.rs" || o == "h:tests/x.rs" || o == "1"),
            "{asked:?}"
        );
    }

    #[test]
    fn removed_lines_are_placed_between_new_lines() {
        // Removed only (d = 0: after line 7), and removed and added (before line 20), each with
        // its old line number and the old blob; a new file has no old blob.
        let diff = "diff --git a/t.rs b/t.rs\nindex 0a1b..2c3d 100644\n--- a/t.rs\n+++ b/t.rs\n\
@@ -8 +7,0 @@\n-x\n@@ -21,2 +20 @@\n-y\n-z\n+w\n\
diff --git a/n.rs b/n.rs\nnew file mode 100644\nindex 0000000..4e5f\n--- /dev/null\n+++ b/n.rs\n\
@@ -0,0 +1 @@\n+n\n";
        assert_eq!(
            added_lines(diff),
            vec![
                AddedFile {
                    path: "t.rs".into(),
                    lines: vec![(20, "w".into())],
                    removed: vec![
                        (7, 8, "x".into()),
                        (19, 21, "y".into()),
                        (19, 22, "z".into())
                    ],
                    old_blob: Some("0a1b".into()),
                },
                AddedFile {
                    path: "n.rs".into(),
                    lines: vec![(1, "n".into())],
                    removed: vec![],
                    old_blob: None,
                }
            ]
        );
    }

    #[test]
    fn test_functions_span_their_attribute_to_their_closing_brace() {
        let src = "fn helper() {\n}\n\n#[test] // spec: QA-122\nfn first() {\n    let x = {\n        1\n    };\n    // }\n}\n\n#[tokio::test]\n#[ignore = \"slow\"]\nasync fn second() {}\n#[cfg(test)]\nfn not_a_test() {}\n";
        assert_eq!(
            test_spans(src),
            vec![("first".to_string(), 4, 10), ("second".to_string(), 12, 14)]
        );
        assert_eq!(test_spans("#[test]\n"), vec![]);
    }

    /// A `#[test]` in a block comment or a string opens no span.
    #[test]
    fn a_test_attribute_that_is_not_code_opens_no_span() {
        let src = "/*\n#[test]\n*/ fn helper() {\n    1;\n}\nconst S: &str = \"\n#[test]\n\";\nfn other() {}\n#[test]\nfn real() {}\n";
        assert_eq!(test_spans(src), vec![("real".to_string(), 10, 11)]);
    }

    /// A one-line test, `#[tokio::test(...)]`, a `where` clause with the brace on its own line,
    /// and `'\\'`, `br#"{"#` and `&'a str` in a body.
    #[test]
    fn test_spans_edge_cases() {
        let src = r####"#[test] fn one() {}
#[tokio::test(flavor = "multi_thread")]
async fn flavored() {
    let _ = 1;
}
#[test]
fn bounded<T>()
where
    T: Copy,
{
    let a = '\\';
    let b = br#"{"#;
    let c: &'a str = "";
}
#[test]
#[ignore = "slow"] // and a comment
#[cfg_attr(
    windows,
    ignore
)]
fn last() {}
"####;
        assert_eq!(
            test_spans(src),
            vec![
                ("one".to_string(), 1, 1),
                ("flavored".to_string(), 2, 5),
                ("bounded".to_string(), 6, 14),
                ("last".to_string(), 15, 21),
            ]
        );
    }

    /// Braces in strings, characters and comments aren't counted: each test ends at its own
    /// closing brace.
    #[test]
    fn braces_that_are_not_code_move_no_span() {
        let src = r####"#[test]
fn strings() {
    let a = "{";
    let b = "\"{";
    let c = r#"{"#;
    let d = r##"}"# {"##;
    let e = b"{";
    let f = br"{";
    let g = "two
lines {";
}
#[test]
fn chars<'a>(x: &'a str) {
    let a = '}';
    let b = '\'';
    let c = '\u{7b}';
    let d = b'{';
    let e = '"';
    'outer: loop {
        break 'outer;
    }
}
#[test]
fn comments() {
    // {
    /* { /* nested { */ still a comment { */
    let r#fn = 1;
}
#[test]
fn after() {}
"####;
        assert_eq!(
            test_spans(src),
            vec![
                ("strings".to_string(), 1, 11),
                ("chars".to_string(), 12, 22),
                ("comments".to_string(), 23, 28),
                ("after".to_string(), 29, 30),
            ]
        );
    }

    /// The merge check's cases (Task 7): a fix with no regression test, one with neither a
    /// detector nor a reason, and each valid form.
    #[test] // spec: QA-122
    fn judge_refuses_what_a_bug_fix_lacks_and_accepts_each_valid_form() {
        let known = |n: &str| -> Result<bool> { Ok(n == "stall_is_caught") };
        let run = |c: Commit| judge(&[c], &mut |n| known(n)).unwrap();

        // Valid: a detector, or a reason.
        for t in [
            [
                ("Regression-test", "stall_is_caught"),
                ("Detector", "job_held"),
            ],
            [
                ("regression-test", "stall_is_caught"),
                ("No-detector", "a typo in a label; nothing to detect"),
            ],
        ] {
            assert_eq!(run(commit("a1", "Fix the stall", &t)), vec![], "{t:?}");
        }
        // Every detector of the list is accepted.
        for d in DETECTORS {
            let t = [("Regression-test", "stall_is_caught"), ("Detector", *d)];
            assert_eq!(run(commit("a1", "Fix the stall", &t)), vec![], "{d}");
        }

        let lacks = |c: Commit| -> Vec<String> {
            let f = run(c);
            assert_eq!(f.len(), 1, "{f:?}");
            f[0].lacks.clone()
        };
        // No regression test.
        let l = lacks(commit("b2", "Fix the stall", &[("Detector", "job_held")]));
        assert_eq!(l.len(), 1, "{l:?}");
        assert!(
            l[0].contains("no line `Regression-test: <test name>`"),
            "{l:?}"
        );
        // One that names no test the range adds or changes.
        let l = lacks(commit(
            "b2",
            "Fix the stall",
            &[("Regression-test", "nowhere"), ("Detector", "job_held")],
        ));
        assert!(
            l[0].contains("`Regression-test: nowhere` names no test this range adds or changes"),
            "{l:?}"
        );
        // Neither a detector nor a reason.
        let l = lacks(commit(
            "c3",
            "fix: the stall",
            &[("Regression-test", "stall_is_caught")],
        ));
        assert_eq!(
            l,
            ["no line `Detector: <id>` or `No-detector: <reason>`"],
            "{l:?}"
        );
        // An unknown detector, and an empty reason.
        let l = lacks(commit(
            "d4",
            "Fix the stall",
            &[
                ("Regression-test", "stall_is_caught"),
                ("Detector", "stall_watch"),
            ],
        ));
        assert!(
            l[0].contains("`Detector: stall_watch` is not a known detector"),
            "{l:?}"
        );
        let l = lacks(commit(
            "e5",
            "Fix the stall",
            &[("Regression-test", "stall_is_caught"), ("No-detector", "")],
        ));
        assert_eq!(l, ["`No-detector:` gives no reason"], "{l:?}");
        // Both missing: both said.
        assert_eq!(lacks(commit("f6", "Fixed it", &[])).len(), 2);
        // A Fixes trailer makes a bug fix of any subject.
        assert_eq!(
            lacks(commit("f7", "Add the queue", &[("Fixes", "F-0a1b2c")])).len(),
            2
        );

        // Not bug fixes, and merge commits: nothing asked.
        let mut merge = commit("g8", "Fix the merge", &[]);
        merge.parents = 2;
        let others = [commit("h9", "Fixture data", &[]), merge];
        assert_eq!(judge(&others, &mut |n| known(n)).unwrap(), vec![]);

        // The line names the commit, its subject and what it lacks.
        let f = run(commit(
            "0123456789abcdef",
            "Fix the stall",
            &[("Detector", "job_held")],
        ));
        assert_eq!(
            f[0].line(),
            "0123456 Fix the stall: no line `Regression-test: <test name>`"
        );
    }

    #[test]
    fn ranges() {
        assert_eq!(parse_range("a..b").unwrap(), ("a", "b"));
        assert_eq!(
            parse_range("origin/main..HEAD").unwrap(),
            ("origin/main", "HEAD")
        );
        for bad in ["a...b", "..b", "a..", "a", ""] {
            assert!(parse_range(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn every_git_command_takes_no_optional_lock() {
        let cmd = git_command(Path::new("."), &["log"]);
        assert!(
            cmd.get_envs()
                .any(|(k, v)| k == "GIT_OPTIONAL_LOCKS" && v == Some("0".as_ref())),
        );
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(args[0], "--no-optional-locks");
    }

    // ---- a real repository ------------------------------------------------------------------

    pub(in crate::dev) struct Repo {
        _tmp: tempfile::TempDir,
        pub(in crate::dev) dir: std::path::PathBuf,
    }

    impl Repo {
        pub(in crate::dev) fn new() -> Repo {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path().join("repo");
            std::fs::create_dir_all(&dir).unwrap();
            let r = Repo { _tmp: tmp, dir };
            r.git(&["-c", "init.defaultBranch=main", "init", "-q"]);
            r.git(&["config", "user.name", "Fix Check Test"]);
            r.git(&["config", "user.email", "fix-check@test.invalid"]);
            r.git(&["config", "commit.gpgsign", "false"]);
            r.git(&["config", "core.autocrlf", "false"]);
            r
        }

        fn git(&self, args: &[&str]) -> String {
            let out = Command::new("git")
                .arg("-C")
                .arg(&self.dir)
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env(
                    "GIT_CONFIG_GLOBAL",
                    if cfg!(windows) { "NUL" } else { "/dev/null" },
                )
                .output()
                .expect("git must be installed");
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        }

        pub(in crate::dev) fn write(&self, rel: &str, text: &str) {
            let p = self.dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }

        pub(in crate::dev) fn commit(&self, message: &str) -> String {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "--allow-empty", "-m", message]);
            self.git(&["rev-parse", "HEAD"])
        }
    }

    const LIB: &str =
        "pub fn stall() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn old() {}\n}\n";

    #[test] // spec: QA-122
    fn check_reads_a_real_range() {
        let r = Repo::new();
        r.write("src/lib.rs", LIB);
        let base = r.commit("Add the queue");

        // Valid: a new test in tests/, a detector.
        r.write("tests/stall.rs", "#[test]\nfn stall_is_caught() {}\n");
        r.commit(
            "Fix the queue stall\n\nRegression-test: stall_is_caught\nDetector: job_held\nCo-Authored-By: Someone <fix-check@test.invalid>",
        );
        // Valid: a test added in the source file's test module, and a reason.
        let with_resumes = LIB.replace(
            "fn old() {}",
            "fn old() {}\n    #[test]\n    fn resumes() {}",
        );
        r.write("src/lib.rs", &with_resumes);
        r.commit("fix(core): resume\n\nRegression-test: lib::tests::resumes\nNo-detector: a wrong constant; nothing to watch");
        // Valid: the lines above the Co-Authored-By paragraph, outside git's trailer block.
        r.commit(
            "Fix the queue stall again\n\nRegression-test: stall_is_caught\nDetector: job_held\n\nCo-Authored-By: Someone <fix-check@test.invalid>",
        );
        // No trailers at all.
        let bare = r.commit("Fix the log cap");
        // A `Fixes:` line followed by prose: a bug fix, lacking both.
        let prose = r.commit(
            "Tidy the queue\n\nFixes: F-0a1b2d\nThe queue held a job after a resume.\n\nCo-Authored-By: Someone <fix-check@test.invalid>",
        );
        // A name only outside the test module, and an empty reason.
        r.write(
            "src/lib.rs",
            &format!("pub fn halts() {{}}\n{with_resumes}"),
        );
        let outside =
            r.commit("Add halts\n\nFixes: F-0a1b2c\nRegression-test: halts\nNo-detector:");
        // Not a fix.
        r.commit("Fixture for the queue");
        // A merge commit is skipped.
        r.git(&["checkout", "-q", "-b", "side", &base]);
        r.write("side.txt", "x\n");
        r.commit("Add side");
        r.git(&["checkout", "-q", "main"]);
        r.git(&["merge", "-q", "--no-ff", "-m", "Fix merge of side", "side"]);
        let head = r.git(&["rev-parse", "HEAD"]);

        let found = check(&r.dir, &base, &head).unwrap();
        let lines: Vec<String> = found.iter().map(Failure::line).collect();
        assert_eq!(found.len(), 3, "{lines:#?}");
        assert_eq!(found[0].sha, outside, "{lines:#?}");
        assert_eq!(
            found[0].lacks,
            [
                "`Regression-test: halts` names no test this range adds or changes",
                "`No-detector:` gives no reason"
            ],
            "{lines:#?}"
        );
        assert_eq!(found[1].sha, prose, "{lines:#?}");
        assert_eq!(found[1].lacks.len(), 2, "{lines:#?}");
        assert_eq!(found[2].sha, bare);
        assert_eq!(
            lines[2],
            format!(
                "{} Fix the log cap: no line `Regression-test: <test name>`; no line `Detector: <id>` or `No-detector: <reason>`",
                &bare[..7]
            )
        );

        // Short names and refs resolve; a bad range is an error, never a pass.
        assert_eq!(check(&r.dir, &base, "main").unwrap().len(), 3);
        assert!(check(&r.dir, "nowhere", "main").is_err());
        assert!(check(&r.dir, "-x", "main").is_err());
        assert_eq!(check(&r.dir, &head, &head).unwrap(), vec![]);
    }

    const SUITE: &str = "fn helper() -> u32 {\n    1\n}\n\n#[test]\nfn stall_is_caught() {\n    let n = helper();\n    assert_eq!(n, 1);\n}\n\n#[test]\nfn other() {\n    assert!(true);\n}\n";

    /// A test whose body alone changed counts (a line added, or one removed); a change outside
    /// every test doesn't count for a test beside it; a renamed test counts under its new name.
    #[test] // spec: QA-122
    fn a_test_counts_when_a_line_of_its_body_changed() {
        let r = Repo::new();
        r.write("tests/stall.rs", SUITE);
        let base = r.commit("Add the tests");
        let fix = |name: &str| format!("Fix the stall\n\nRegression-test: {name}\nNo-detector: x");

        // A line added inside the body.
        r.write(
            "tests/stall.rs",
            &SUITE.replace(
                "    let n = helper();\n",
                "    let n = helper();\n    let _m = n;\n",
            ),
        );
        let added = r.commit(&fix("stall_is_caught"));
        assert_eq!(check(&r.dir, &base, &added).unwrap(), vec![]);
        // A line removed inside the body (its name line untouched).
        r.write(
            "tests/stall.rs",
            &SUITE.replace("    assert_eq!(n, 1);\n", ""),
        );
        let removed = r.commit(&fix("stall_is_caught"));
        assert_eq!(check(&r.dir, &added, &removed).unwrap(), vec![]);
        // A change outside every test: not a change of the test beside it.
        r.write("tests/stall.rs", &SUITE.replace("    1\n}", "    2\n}"));
        let outside = r.commit(&fix("other"));
        let found = check(&r.dir, &removed, &outside).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(
            found[0].lacks,
            ["`Regression-test: other` names no test this range adds or changes"]
        );
        // The same in a source file's test module: a body-only change counts there too.
        let lib = "pub fn stall() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn old() {\n        let _ = 1;\n    }\n}\n";
        r.write("src/lib.rs", lib);
        let lib_base = r.commit("Add the lib");
        r.write("src/lib.rs", &lib.replace("let _ = 1;", "let _ = 2;"));
        let body = r.commit(&fix("lib::tests::old"));
        assert_eq!(check(&r.dir, &lib_base, &body).unwrap(), vec![]);
        // A renamed test in a test file, its body unchanged: its new name is on an added line
        // (the name rule).
        r.write(
            "tests/stall.rs",
            &SUITE.replace("fn other()", "fn renamed()"),
        );
        let renamed = r.commit(&fix("renamed"));
        assert_eq!(check(&r.dir, &body, &renamed).unwrap(), vec![]);
        // A renamed test in a module file that is neither a test path nor holds a
        // `#[cfg(test)] mod`, so only the body rule sees it: its `fn` line is inside its span.
        let checks = "#[test]\nfn before() {\n    assert!(true);\n}\n";
        r.write("src/checks.rs", checks);
        let checks_base = r.commit("Add the checks");
        r.write(
            "src/checks.rs",
            &checks.replace("fn before()", "fn after()"),
        );
        let moved = r.commit(&fix("after"));
        assert_eq!(check(&r.dir, &checks_base, &moved).unwrap(), vec![]);
        // Its old name isn't a test at the head, so it names no changed test.
        let gone = r.commit(&fix("before"));
        assert_eq!(check(&r.dir, &checks_base, &gone).unwrap().len(), 1);
    }

    /// A blank line, a comment or an attribute changes no test: `#[ignore]` above a test never
    /// makes it count. A real line of its body still does.
    #[test] // spec: QA-122
    fn an_edit_that_changes_no_test_code_does_not_count() {
        let r = Repo::new();
        r.write("tests/stall.rs", SUITE);
        let base = r.commit("Add the tests");
        let fix = |name: &str| format!("Fix the stall\n\nRegression-test: {name}\nNo-detector: x");
        let lacks = ["`Regression-test: stall_is_caught` names no test this range adds or changes"];

        // Comments and a blank line added, and a comment removed, inside the body.
        let commented = SUITE.replace(
            "    let n = helper();\n",
            "    // why\n    /// and\n    /* how */\n\n    let n = helper();\n",
        );
        r.write("tests/stall.rs", &commented);
        let with_comments = r.commit(&fix("stall_is_caught"));
        let found = check(&r.dir, &base, &with_comments).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].lacks, lacks);
        r.write("tests/stall.rs", SUITE);
        let uncommented = r.commit(&fix("stall_is_caught"));
        let found = check(&r.dir, &with_comments, &uncommented).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        // An `#[ignore]` added to it.
        r.write(
            "tests/stall.rs",
            &SUITE.replace(
                "#[test]\nfn stall_is_caught",
                "#[test]\n#[ignore] // flaky\nfn stall_is_caught",
            ),
        );
        let ignored = r.commit(&fix("stall_is_caught"));
        let found = check(&r.dir, &uncommented, &ignored).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].lacks, lacks);
        // A three-line block comment inside its body, then its middle line alone removed (a
        // comment in the old text, though it reads as code alone).
        let blocked = SUITE.replace(
            "    let n = helper();\n",
            "    /*\n    let n = 2;\n    */\n    let n = helper();\n",
        );
        r.write("tests/stall.rs", &blocked);
        let with_block = r.commit(&fix("stall_is_caught"));
        let found = check(&r.dir, &ignored, &with_block).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].lacks, lacks);
        r.write("tests/stall.rs", &blocked.replace("    let n = 2;\n", ""));
        let thinned = r.commit(&fix("stall_is_caught"));
        let found = check(&r.dir, &with_block, &thinned).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].lacks, lacks);
        r.write("tests/stall.rs", SUITE);
        let ignored = r.commit("Put the tests back");
        // An `ignore` in an attribute over several lines.
        let multi = SUITE.replace(
            "#[test]\nfn stall_is_caught",
            "#[test]\n#[cfg_attr(\n    windows,\n    ignore\n)]\nfn stall_is_caught",
        );
        r.write("tests/stall.rs", &multi);
        let multi_ignored = r.commit(&fix("stall_is_caught"));
        let found = check(&r.dir, &ignored, &multi_ignored).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].lacks, lacks);
        // Behind that attribute, a real line of its body still counts.
        r.write(
            "tests/stall.rs",
            &multi.replace("assert_eq!(n, 1);", "assert_eq!(n, 1, \"one\");"),
        );
        let multi_edited = r.commit(&fix("stall_is_caught"));
        assert_eq!(
            check(&r.dir, &multi_ignored, &multi_edited).unwrap(),
            vec![]
        );
        r.write("tests/stall.rs", SUITE);
        let ignored = r.commit("Put the tests back again");
        // A comment naming it, outside every test, and nothing else.
        r.write(
            "tests/stall.rs",
            &format!("// stall_is_caught once stalled\n{SUITE}"),
        );
        let named = r.commit(&fix("stall_is_caught"));
        let found = check(&r.dir, &ignored, &named).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].lacks, lacks);
        // A real line of its body.
        r.write(
            "tests/stall.rs",
            &SUITE.replace("assert_eq!(n, 1);", "assert_eq!(n, 1, \"one\");"),
        );
        let real = r.commit(&fix("stall_is_caught"));
        assert_eq!(check(&r.dir, &named, &real).unwrap(), vec![]);
    }

    #[test]
    fn a_line_alone_holds_code_or_not() {
        for code in [
            "    let n = 1;",
            "x // note",
            "#[test] fn a() {}",
            "*x = 1;",
            "}",
            "let s = \"// not a comment\";",
            "/* a */ let a = 1;",
        ] {
            assert!(is_code_line(code), "{code}");
        }
        for not in [
            "",
            "   ",
            "    // why",
            "    /// doc",
            "/* how */",
            "#[ignore = \"flaky\"]",
            "    #[cfg(test)]",
            "#![allow(x)]",
            "#[ignore] // flaky",
            "#[ignore = \"x\"] /* why */",
        ] {
            assert!(!is_code_line(not), "{not:?}");
        }
    }

    /// In a file's text, a block comment's inner lines are comment and a string's are code.
    #[test]
    fn code_lines_carry_comments_and_strings_across_lines() {
        let src = "fn a() {\n    /*\n    inner { words\n    */\n    let x = 1; /* a\n    b */\n    let s = \"one\n// two\";\n}";
        assert_eq!(
            code_lines(src),
            [true, false, false, false, true, false, true, true, true]
        );
        // An attribute over several lines is attribute only, its brackets counted in code
        // alone; code after its `]` counts.
        let src = "#[cfg_attr(\n    windows,\n    ignore\n)]\n#[doc = \"]\"] #[cfg_attr(\n    x, ignore)] fn b() {}\n#![allow(\n    y\n)]\nlet r#fn = [1];";
        assert_eq!(
            code_lines(src),
            [
                false, false, false, false, false, true, false, false, false, true
            ]
        );
    }

    /// A comment that names a test is no test in a Python, QML or JavaScript file either; the
    /// test itself, beside a comment, is one.
    #[test] // spec: QA-122
    fn a_comment_in_a_python_or_qml_test_file_is_no_test() {
        for (path, comment, test) in [
            (
                "tools/test_pack.py",
                "import pack\n    # test_stall is still to be written\n",
                "import pack\n# The stall.\ndef test_stall():\n    pack.run()\n",
            ),
            (
                "qml/tst_a.qml",
                "TestCase {\n    /*\n    test_stall is still to be written\n    */\n}\n",
                "TestCase {\n    /* The stall. */\n    function test_stall() { run() }\n}\n",
            ),
            (
                "tests/a.js",
                "/*\n test_stall is still to be written\n*/\nrun()\n",
                "// The stall.\nfunction test_stall() { run() }\n",
            ),
        ] {
            let r = Repo::new();
            r.write("tests/stall.rs", SUITE);
            let base = r.commit("Add the tests");
            r.write(path, comment);
            let fix = "Fix the stall\n\nRegression-test: test_stall\nNo-detector: x";
            let head = r.commit(fix);
            let found = check(&r.dir, &base, &head).unwrap();
            assert_eq!(found.len(), 1, "{path}: {found:?}");
            r.write(path, test);
            let head = r.commit("Write the test");
            assert_eq!(check(&r.dir, &base, &head).unwrap(), vec![], "{path}");
        }
    }

    /// A range that deletes a `.rs` file, and renames another, beside a valid fix still passes.
    #[test] // spec: QA-122
    fn a_deleted_or_renamed_rust_file_beside_a_fix_passes() {
        let r = Repo::new();
        r.write("tests/stall.rs", SUITE);
        r.write("src/old.rs", "pub fn old() {\n    1;\n}\n");
        r.write("src/moved.rs", "pub fn moved() {\n    1;\n}\n");
        let base = r.commit("Add");
        std::fs::remove_file(r.dir.join("src/old.rs")).unwrap();
        r.git(&["mv", "src/moved.rs", "src/elsewhere.rs"]);
        r.write(
            "tests/stall.rs",
            &SUITE.replace("assert_eq!(n, 1);", "assert_eq!(n, 1, \"x\");"),
        );
        let head = r.commit("Fix the stall\n\nRegression-test: stall_is_caught\nNo-detector: x");
        assert_eq!(check(&r.dir, &base, &head).unwrap(), vec![]);
    }

    /// An object git answers `missing` for has no text; the others are read in order.
    #[test]
    fn a_missing_object_has_no_text() {
        let r = Repo::new();
        r.write("tests/stall.rs", SUITE);
        r.commit("Add");
        let objects = [
            "HEAD:nope.rs".to_string(),
            "HEAD:tests/stall.rs".to_string(),
        ];
        let texts = texts_at(&r.dir, &objects).unwrap();
        assert_eq!(texts["HEAD:nope.rs"], None);
        assert_eq!(texts["HEAD:tests/stall.rs"].as_deref(), Some(SUITE));
    }

    /// A test that only moved to another file, split off with others or re-wrapped, is no test
    /// this range adds or changes; one that moved and changed is, in Rust and in QML.
    #[test] // spec: QA-122
    fn a_test_that_only_moved_names_no_changed_test() {
        let rust = |body: &str| format!("#[test]\nfn stall() {{\n    {body}\n}}\n");
        let qml = |body: &str| {
            format!("TestCase {{\n    function test_stall() {{\n        {body}\n    }}\n}}\n")
        };
        for (name, from, to, old, moved, changed) in [
            (
                "stall",
                "tests/a.rs",
                "tests/a/part.rs",
                rust("assert_eq!(1, 1);"),
                rust("// It moved.\n    assert_eq!(\n        1,\n        1,\n    );"),
                rust("assert_eq!(1, 2);"),
            ),
            (
                "test_stall",
                "qml/tst_a.qml",
                "qml/tst_b.qml",
                qml("compare(1, 1)"),
                qml("// It moved.\n        compare(1, 1)"),
                qml("compare(1, 2)"),
            ),
        ] {
            let r = Repo::new();
            let rest = "// What stays.\n".repeat(20);
            r.write(from, &format!("{rest}{old}"));
            let base = r.commit("Add the tests");
            let fix = format!("Fix the stall\n\nRegression-test: {name}\nNo-detector: x");
            r.write(from, &rest);
            r.write(to, &moved);
            let head = r.commit(&fix);
            let found = check(&r.dir, &base, &head).unwrap();
            assert_eq!(found.len(), 1, "{to}: {found:?}");
            r.write(to, &changed);
            let head = r.commit("Change the test");
            assert_eq!(check(&r.dir, &base, &head).unwrap(), vec![], "{to}");
        }
    }

    /// Renames are detected: a test file moved unchanged adds no test lines.
    #[test] // spec: QA-122
    fn a_moved_test_file_adds_no_tests() {
        let r = Repo::new();
        r.write(
            "tests/old.rs",
            "#[test]\nfn old_case() {}\n#[test]\nfn other() {}\n",
        );
        let base = r.commit("Add the tests");
        r.git(&["mv", "tests/old.rs", "tests/new.rs"]);
        let moved = r.commit("Fix the layout\n\nRegression-test: old_case\nNo-detector: a move");
        let found = check(&r.dir, &base, &moved).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(
            found[0].lacks,
            ["`Regression-test: old_case` names no test this range adds or changes"]
        );
    }
}
