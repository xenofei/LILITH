//! Tests compared between two commits, whatever file or line they stand on: what the approval
//! report ([`super::guard`], QA-021) and the bug-fix check ([`super::fix_check`], QA-122) know
//! about removed, moved and changed tests.
//!
//! **Which files.** [`changed_tests`] reads every ordinary file changed since the merge base that
//! ends in `.rs` or is named `tst_*.qml`, before and after. Git's rename detection plays no part.
//!
//! **A Rust test** has an attribute `#[test]` or `#[<path>::test(...)]` in code, and runs from
//! the first attribute of the function to its closing brace. **A QML test** is a
//! `function test_<name>(` up to the closing brace at the same indentation (or on the same line);
//! a `test_<name>_data` function beside it belongs to it, as its `attrs`. Comments and layout
//! don't count, all attributes and all texts in quotes do.
//!
//! **What can't be read is said** ([`Tests::unread`]): a file with a test that has no plain
//! function (its name comes from a macro, say), a test inside a `macro_rules!`, a data function
//! without its test, or braces that don't match up.
//!
//! **What "moved" doesn't show:** whether the new file is part of the build, and whether a
//! helper, a constant or a setting around the test means something else there.

use super::fix_check::{Lexed, git, lex, texts_at};
use anyhow::{Context, Result, bail};
use std::collections::HashMap;
use std::path::Path;

/// One test function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TestFn {
    pub name: String,
    /// The file it stands in, repo-relative.
    pub path: String,
    /// All attributes of a Rust test; the data function of a QML test.
    pub attrs: String,
    /// The function without its comments and layout.
    pub body: String,
}

/// The tests of some files.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Tests {
    pub found: Vec<TestFn>,
    /// The files with a test that couldn't be read for certain.
    pub unread: Vec<String>,
}

/// What became of the tests ([`compare`]). Pairs are `(before, after)`.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Compared {
    pub removed: Vec<TestFn>,
    pub moved: Vec<(TestFn, TestFn)>,
    pub moved_changed: Vec<(TestFn, TestFn)>,
    /// The tests, as they are now, with an `ignore` that they didn't have before.
    pub switched_off: Vec<TestFn>,
    pub unread: Vec<String>,
}

/// Whether the file `path` is a QML test file, `tst_*.qml`.
fn is_qml_test(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
    name.starts_with("tst_") && name.ends_with(".qml")
}

/// The tests of one file's text.
pub(super) fn tests_in(path: &str, text: &str) -> Tests {
    let (found, all_read) = if is_qml_test(path) {
        qml_tests(path, text)
    } else {
        rust_tests(path, text)
    };
    Tests {
        found,
        unread: if all_read { vec![] } else { vec![path.into()] },
    }
}

/// The tests of the files changed between the merge base of `base` and `head`, and `head`: as
/// they were, and as they are.
pub(super) fn changed_tests(repo: &Path, base: &str, head: &str) -> Result<(Tests, Tests)> {
    let raw = git(
        repo,
        &[
            "diff",
            "--raw",
            "-z",
            "--no-renames",
            "--no-abbrev",
            "--no-ext-diff",
            "--no-relative",
            &format!("{base}...{head}"),
            "--",
        ],
    )?;
    // `(path, blob)` of each file before and after.
    let (mut old, mut new) = (Vec::new(), Vec::new());
    let raw = String::from_utf8_lossy(&raw);
    let mut fields = raw.split('\0').filter(|f| !f.is_empty());
    while let (Some(meta), path) = (fields.next(), fields.next()) {
        // `:<old mode> <new mode> <old blob> <new blob> <status>`
        let parts: Vec<&str> = meta.trim_start_matches(':').split(' ').collect();
        let ([old_mode, new_mode, old_blob, new_blob, _], Some(path)) = (&parts[..], path) else {
            bail!("git raw diff: unexpected entry `{meta}`");
        };
        if !path.to_ascii_lowercase().ends_with(".rs") && !is_qml_test(path) {
            continue;
        }
        for (side, mode, blob) in [
            (&mut old, old_mode, old_blob),
            (&mut new, new_mode, new_blob),
        ] {
            if matches!(*mode, "100644" | "100755") {
                side.push((path, blob.to_string()));
            }
        }
    }
    let blobs: Vec<String> = old.iter().chain(&new).map(|(_, b)| b.clone()).collect();
    let texts = texts_at(repo, &blobs)?;
    let read = |files: &[(&str, String)]| -> Result<Tests> {
        let mut all = Tests::default();
        for (path, blob) in files {
            let text = texts.get(blob).and_then(Option::as_deref);
            let tests = tests_in(path, text.with_context(|| format!("no text for {blob}"))?);
            all.found.extend(tests.found);
            all.unread.extend(tests.unread);
        }
        Ok(all)
    };
    Ok((read(&old)?, read(&new)?))
}

/// Pairs the tests one to one by name: in the same file, else in another one, each time the
/// unchanged ones first. A test left over was removed, so a renamed one counts as removed.
pub(super) fn compare(old: &Tests, new: &Tests) -> Compared {
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, t) in new.found.iter().enumerate() {
        by_name.entry(&t.name).or_default().push(i);
    }
    let same = |a: &TestFn, b: &TestFn| a.attrs == b.attrs && a.body == b.body;
    // The old test's index by the new one's, and the other way round.
    let mut before: Vec<Option<usize>> = vec![None; new.found.len()];
    let mut after: Vec<Option<usize>> = vec![None; old.found.len()];
    for (same_file, unchanged) in [(true, true), (true, false), (false, true), (false, false)] {
        for (i, o) in old.found.iter().enumerate() {
            if after[i].is_some() {
                continue;
            }
            let named = by_name.get(o.name.as_str()).map_or(&[][..], |v| v);
            after[i] = named.iter().copied().find(|&j| {
                let n = &new.found[j];
                before[j].is_none()
                    && (!same_file || n.path == o.path)
                    && (!unchanged || same(o, n))
            });
            if let Some(j) = after[i] {
                before[j] = Some(i);
            }
        }
    }
    let mut out = Compared::default();
    for (o, j) in old.found.iter().zip(after) {
        match j.map(|j| &new.found[j]) {
            None => out.removed.push(o.clone()),
            Some(n) if n.path == o.path => {}
            Some(n) if same(o, n) => out.moved.push((o.clone(), n.clone())),
            Some(n) => out.moved_changed.push((o.clone(), n.clone())),
        }
    }
    for (n, i) in new.found.iter().zip(before) {
        let had = i.map(|i| ignores(&old.found[i])).unwrap_or_default();
        if ignores(n).iter().any(|a| !had.contains(a)) {
            out.switched_off.push(n.clone());
        }
    }
    out.unread = old.unread.iter().chain(&new.unread).cloned().collect();
    out.unread.sort();
    out.unread.dedup();
    out
}

/// The attributes of a Rust test that hold the word `ignore` in code (`cfg_attr` ones too).
fn ignores(t: &TestFn) -> Vec<String> {
    if is_qml_test(&t.path) {
        return Vec::new();
    }
    let tokens = tokens(&lex(&t.attrs));
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(end) = close(&tokens, i + 1) {
        if tokens[i..end].iter().any(|t| t.text == "ignore") {
            out.push(join(&tokens[i..=end]));
        }
        i = end + 1;
    }
    out
}

// ---- reading a file ----

/// A word, a text in quotes, a run of operator characters or one other character.
struct Token {
    /// Its first character's index in the text.
    at: usize,
    text: String,
}

/// The tokens of a text, without its comments and layout. Operator characters that stand
/// together stay together: `a && b` is not `a & &b`.
fn tokens(lexed: &[(char, Lexed)]) -> Vec<Token> {
    #[derive(PartialEq)]
    enum Kind {
        Word,
        Literal,
        Operator,
        Single,
    }
    let mut out: Vec<Token> = Vec::new();
    // The kind of the character just before, when a token holds it.
    let mut last = None;
    for (at, &(ch, lexed)) in lexed.iter().enumerate() {
        let kind = match lexed {
            Lexed::Comment => None,
            Lexed::Literal => Some(Kind::Literal),
            Lexed::Code if ch.is_whitespace() => None,
            Lexed::Code if ch.is_alphanumeric() || ch == '_' => Some(Kind::Word),
            Lexed::Code if "=<>!&|+-*/%^:".contains(ch) => Some(Kind::Operator),
            Lexed::Code => Some(Kind::Single),
        };
        match out.last_mut() {
            Some(t) if kind.is_some() && kind == last && kind != Some(Kind::Single) => {
                t.text.push(ch);
            }
            _ if kind.is_some() => out.push(Token {
                at,
                text: ch.into(),
            }),
            _ => {}
        }
        last = kind;
    }
    out
}

/// Tokens as one text: a space between them, and no comma before a closing bracket (rustfmt adds
/// one when it wraps a list).
fn join(tokens: &[Token]) -> String {
    let closes = |t: &Token| matches!(t.text.as_str(), ")" | "]" | "}");
    let kept = tokens
        .iter()
        .enumerate()
        .filter(|(i, t)| t.text != "," || !tokens.get(i + 1).is_some_and(closes));
    kept.map(|(_, t)| t.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

fn is(tokens: &[Token], i: usize, text: &str) -> bool {
    tokens.get(i).is_some_and(|t| t.text == text)
}

/// Where the bracket that opens at `open` closes; `None` when it doesn't, or none opens there.
fn close(tokens: &[Token], open: usize) -> Option<usize> {
    let opens = tokens.get(open)?.text.as_str();
    let closes = match opens {
        "(" => ")",
        "[" => "]",
        "{" => "}",
        _ => return None,
    };
    let mut depth = 0usize;
    (open..tokens.len()).find(|&i| {
        if is(tokens, i, opens) {
            depth += 1;
        } else if is(tokens, i, closes) {
            depth -= 1;
        }
        depth == 0
    })
}

/// Where the body of the function whose signature goes on at `i` closes.
fn body_end(tokens: &[Token], mut i: usize) -> Option<usize> {
    loop {
        match tokens.get(i)?.text.as_str() {
            "{" => return close(tokens, i),
            "(" | "[" => i = close(tokens, i)? + 1,
            ")" | "]" | "}" | ";" => return None,
            _ => i += 1,
        }
    }
}

/// Whether every brace has its partner. In a file that builds it has, so if not, the file was
/// misread somewhere.
fn braces_match(tokens: &[Token]) -> bool {
    let mut depth = 0usize;
    for t in tokens {
        match t.text.as_str() {
            "{" => depth += 1,
            "}" if depth == 0 => return false,
            "}" => depth -= 1,
            _ => {}
        }
    }
    depth == 0
}

/// The name and the end of the plain function that starts at `i`.
fn function(tokens: &[Token], mut i: usize) -> Option<(String, usize)> {
    while !is(tokens, i, "fn") {
        let t = tokens.get(i)?.text.as_str();
        let before_fn = matches!(t, "pub" | "async" | "unsafe" | "const" | "extern");
        if !before_fn && !t.starts_with('"') {
            return None;
        }
        i += 1;
        if t == "pub" && is(tokens, i, "(") {
            i = close(tokens, i)? + 1;
        }
    }
    let name = tokens.get(i + 1)?.text.clone();
    let plain = name.chars().all(|c| c.is_alphanumeric() || c == '_')
        && (is(tokens, i + 2, "(") || is(tokens, i + 2, "<"));
    let end = body_end(tokens, i + 2)?;
    plain.then_some((name, end))
}

/// The tests of a Rust file, and whether every test in it could be read.
fn rust_tests(path: &str, text: &str) -> (Vec<TestFn>, bool) {
    let tokens = tokens(&lex(text));
    let mut found = Vec::new();
    let mut all_read = braces_match(&tokens);
    // Where the `macro_rules!` being read ends.
    let mut macro_end = 0;
    let mut i = 0;
    while i < tokens.len() {
        if is(&tokens, i, "macro_rules") && is(&tokens, i + 1, "!") {
            macro_end = close(&tokens, i + 3).unwrap_or(tokens.len());
        }
        let from = i;
        let mut is_test = false;
        while is(&tokens, i, "#")
            && let Some(end) = close(&tokens, i + 1)
        {
            // `test`, or a path that ends in it, up to its arguments.
            let name = tokens[i + 2..end].iter().take_while(|t| t.text != "(");
            is_test |= name.last().is_some_and(|t| t.text == "test");
            i = end + 1;
        }
        if i == from {
            i += 1;
        }
        if !is_test {
            continue;
        }
        // The scan goes on inside the function, so a test in it is looked at too.
        match function(&tokens, i).filter(|_| i >= macro_end) {
            Some((name, end)) => found.push(TestFn {
                name,
                path: path.into(),
                attrs: join(&tokens[from..i]),
                body: join(&tokens[i..=end]),
            }),
            None => all_read = false,
        }
    }
    (found, all_read)
}

/// The tests of a `tst_*.qml` file, and whether every test in it could be read.
fn qml_tests(path: &str, text: &str) -> (Vec<TestFn>, bool) {
    let lexed = lex_js(text);
    let tokens = tokens(&lexed);
    let mut all_read = braces_match(&tokens);
    // Each with the brace it stands in: a file may hold several test cases.
    let mut found: Vec<(Option<usize>, TestFn)> = Vec::new();
    let mut data = Vec::new();
    // What stands before a character on its line.
    let indent = |at: usize| -> String {
        let line = lexed[..at].iter().rev().take_while(|(ch, _)| *ch != '\n');
        line.map(|(ch, _)| ch).collect()
    };
    for i in 0..tokens.len() {
        let Some(name) = tokens.get(i + 1).map(|t| t.text.as_str()) else {
            break;
        };
        if !is(&tokens, i, "function") || !name.starts_with("test_") {
            continue;
        }
        let from = tokens[i].at;
        let end = is(&tokens, i + 2, "(")
            .then(|| body_end(&tokens, i + 2))
            .flatten()
            .map(|end| tokens[end].at)
            .filter(|&end| {
                let one_line = !lexed[from..end].iter().any(|(ch, _)| *ch == '\n');
                one_line || indent(from) == indent(end)
            });
        let Some(end) = end else {
            all_read = false;
            continue;
        };
        let body = code_text(&lexed[from..=end]);
        let mut depth = 0usize;
        let scope = tokens[..i].iter().rposition(|t| match t.text.as_str() {
            "{" if depth == 0 => true,
            "{" => {
                depth -= 1;
                false
            }
            "}" => {
                depth += 1;
                false
            }
            _ => false,
        });
        if let Some(test) = name.strip_suffix("_data") {
            data.push((scope, test.to_string(), body));
            continue;
        }
        let test = TestFn {
            name: name.into(),
            path: path.into(),
            attrs: String::new(),
            body,
        };
        found.push((scope, test));
    }
    for (scope, name, body) in data {
        match found
            .iter_mut()
            .find(|(s, t)| *s == scope && t.name == name)
        {
            Some((_, t)) => t.attrs.push_str(&body),
            None => all_read = false,
        }
    }
    (found.into_iter().map(|(_, t)| t).collect(), all_read)
}

/// Each character of a JavaScript or QML text and what it is part of, as [`lex`] does for Rust:
/// `"…"` and `'…'` end at the line's end at the latest, `` `…` `` may run on. A regular expression
/// ([`regex_end`]) is a literal too, and a `/*` that never closes is code.
fn lex_js(text: &str) -> Vec<(char, Lexed)> {
    let c: Vec<char> = text.chars().collect();
    let mut kinds = vec![Lexed::Code; c.len()];
    let mut i = 0;
    while i < c.len() {
        let from = i;
        let kind = match (c[i], c.get(i + 1)) {
            ('/', Some('/')) => {
                i += c[i..].iter().take_while(|ch| **ch != '\n').count();
                Lexed::Comment
            }
            ('/', Some('*')) => match c[i + 2..].windows(2).position(|w| w == ['*', '/']) {
                Some(n) => {
                    i += n + 4;
                    Lexed::Comment
                }
                None => {
                    i += 1;
                    Lexed::Code
                }
            },
            (quote @ ('"' | '\'' | '`'), _) => {
                i += 1;
                while i < c.len() && c[i] != quote && (c[i] != '\n' || quote == '`') {
                    i += if c[i] == '\\' { 2 } else { 1 };
                }
                i += 1;
                Lexed::Literal
            }
            ('/', _) if let Some(end) = regex_end(&c, i) => {
                i = end;
                Lexed::Literal
            }
            _ => {
                i += 1;
                Lexed::Code
            }
        };
        i = i.min(c.len());
        kinds[from..i].fill(kind);
    }
    c.into_iter().zip(kinds).collect()
}

/// Where the JavaScript regular expression that starts at the `/` at `from` ends; `None` when
/// that `/` divides: after a value, or with no `/` to close it on its line.
fn regex_end(c: &[char], from: usize) -> Option<usize> {
    let word = |ch: &char| ch.is_alphanumeric() || "_$".contains(*ch);
    let after = |i: Option<usize>| i.map_or(0, |i| i + 1);
    // The word before it, or nothing when another character stands there.
    let end = after(c[..from].iter().rposition(|ch| !ch.is_whitespace()));
    let start = after(c[..end].iter().rposition(|ch| !word(ch)));
    let is_value = if start < end {
        !c[start..end].iter().copied().eq("return".chars())
    } else {
        end > 0 && ")]}\"'`".contains(c[end - 1])
    };
    if is_value {
        return None;
    }
    let mut in_class = false;
    let mut i = from + 1;
    loop {
        match c.get(i)? {
            '\n' => return None,
            '\\' => i += 1,
            '[' => in_class = true,
            ']' => in_class = false,
            '/' if !in_class => return Some(i + 1),
            _ => {}
        }
        i += 1;
    }
}

/// A JavaScript text without comments, indentation and blank lines. Its lines stay apart: a line
/// break can end a statement there.
fn code_text(lexed: &[(char, Lexed)]) -> String {
    let mut out = String::new();
    for &(ch, kind) in lexed {
        match kind {
            Lexed::Comment => {}
            Lexed::Code if ch == '\n' => {
                out.truncate(out.trim_end().len());
                out.push('\n');
            }
            Lexed::Code if ch.is_whitespace() && out.ends_with('\n') => {}
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dev::fix_check::tests::Repo;
    use crate::dev::guard::{render_plain, verdict};

    /// What the approval report says of a change from the files `old` to the files `new` (an
    /// empty text: no such file).
    fn report(old: &[(&str, &str)], new: &[(&str, &str)]) -> String {
        let r = Repo::new();
        r.write("dev/protected-paths.txt", "never-touched.txt\n");
        let commit = |files: &[(&str, &str)]| {
            for (path, text) in files {
                if text.is_empty() {
                    std::fs::remove_file(r.dir.join(path)).unwrap();
                } else {
                    r.write(path, text);
                }
            }
            r.commit("Change")
        };
        let base = commit(old);
        let head = commit(new);
        render_plain(&verdict(&r.dir, &base, &head).unwrap())
    }

    const CLEAN: &str = "Nothing needs approval and nothing looks suspicious.";

    #[test] // spec: QA-021
    fn a_removed_qml_test_is_named() {
        let kept = "    function test_kept() {\n        verify(true)\n    }\n";
        let gone = "    function test_gone() {\n        verify(true)\n    }\n";
        let path = "apps/ui/tests/tst_x.qml";
        assert_eq!(
            report(
                &[(path, &format!("TestCase {{\n{kept}{gone}}}\n"))],
                &[(path, &format!("TestCase {{\n{kept}}}\n"))],
            ),
            format!("Warning: a test was removed in `{path}`: test_gone")
        );
    }

    /// Git keeps the `#[test]` line, so no removed line shows it.
    #[test] // spec: QA-021
    fn a_rust_test_rewritten_under_a_kept_attribute_is_removed() {
        assert_eq!(
            report(
                &[(
                    "tests/a.rs",
                    "#[test]\nfn old() {\n    assert!(one());\n}\n"
                )],
                &[(
                    "tests/a.rs",
                    "#[test]\nfn new() {\n    assert!(two());\n}\n"
                )],
            ),
            "Warning: a test was removed in `tests/a.rs`: old"
        );
    }

    const STAYS: &str = "#[test]\nfn stays() {\n    assert!(one());\n}\n";
    const SLEEPS: &str =
        "#[test]\nfn sleeps() {\n    std::thread::sleep(TICK);\n    assert_eq!(one(), 1);\n}\n";
    const IGNORED: &str =
        "#[ignore = \"desktop\"]\n#[test]\nfn ignored() {\n    assert!(one());\n}\n";

    /// A file split in two, the moved tests changed as `edit` says.
    fn split(edit: impl Fn(&str) -> String) -> String {
        let moved = format!("{SLEEPS}\n{IGNORED}");
        report(
            &[("tests/a.rs", &format!("{STAYS}\n{moved}"))],
            &[
                ("tests/a.rs", &format!("mod part;\n\n{STAYS}")),
                (
                    "tests/a/part.rs",
                    &format!("use super::*;\n\n{}", edit(&moved)),
                ),
            ],
        )
    }

    #[test] // spec: QA-021
    fn a_split_file_gives_one_summary_line() {
        assert_eq!(
            split(str::to_string),
            format!(
                "{CLEAN}\nMoved to another file without a change: 2 tests, and 1 lines with a sleep, a retry or a lint suppression."
            )
        );
    }

    #[test] // spec: QA-021
    fn a_test_that_changed_on_its_move_is_named() {
        let changed = |name: &str| {
            format!(
                "Warning: a test moved and changed: `{name}`, from `tests/a.rs` to `tests/a/part.rs`"
            )
        };
        let one = "Moved to another file without a change: 1 tests, and 1 lines with a sleep, a retry or a lint suppression.";
        assert_eq!(
            split(|t| t.replace("assert_eq!(one(), 1)", "assert_eq!(one(), 2)")),
            format!("{}\n{one}", changed("sleeps"))
        );
        // An attribute counts, above `#[test]` or below it.
        for cfg in [
            "#[cfg(any())]\n#[test]\nfn sleeps",
            "#[test]\n#[cfg(any())]\nfn sleeps",
        ] {
            assert_eq!(
                split(|t| t.replace("#[test]\nfn sleeps", cfg)),
                format!("{}\n{one}", changed("sleeps"))
            );
        }
        assert_eq!(
            split(|t| t.replace("#[test]\nfn sleeps", "#[ignore]\n#[test]\nfn sleeps")),
            format!(
                "{}\nWarning: a test was switched off in `tests/a/part.rs`: sleeps\n{one}",
                changed("sleeps")
            )
        );
    }

    #[test] // spec: QA-021
    fn a_test_in_a_macro_is_said_to_be_unread() {
        let cases = "macro_rules! cases {\n    ($($name:ident)*) => {$(\n        #[test]\n        fn $name() {}\n    )*};\n}\n";
        assert_eq!(
            report(
                &[("src/d.rs", &format!("{cases}cases!(a b);\n"))],
                &[("src/d.rs", &format!("{cases}cases!(a);\n"))],
            ),
            "Warning: not every test in `src/d.rs` could be read, so a removed one might not show here"
        );
    }

    /// `(name, attrs)` of the tests in a text, all of which could be read.
    fn read(path: &str, text: &str) -> Vec<(String, String)> {
        let t = tests_in(path, text);
        assert!(t.unread.is_empty(), "{text}");
        t.found.into_iter().map(|t| (t.name, t.attrs)).collect()
    }

    #[test]
    fn rust_tests_are_read_from_their_code() {
        let src = r####"
const FIXTURE: &str = "#[test] fn in_a_text() {}";
/* #[test] fn in_a_comment() {} */
#[cfg(test)]
fn helper() {}
#[ignore = "it's {"] // why
#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    windows,
    allow(x),
)]
pub(crate) async unsafe extern "C" fn first<const N: usize>(a: [u8; 2]) -> Result<()>
where
    A: B,
{
    let a = br#"}"#;
}
proptest! {
    #[test]
    fn second(x in 0..9) {}
}
"####;
        assert_eq!(
            read("src/a.rs", src),
            [
                (
                    "first".to_string(),
                    r#"# [ ignore = "it's {" ] # [ tokio :: test ( flavor = "multi_thread" ) ] # [ cfg_attr ( windows , allow ( x ) ) ]"#.to_string()
                ),
                ("second".into(), "# [ test ]".into()),
            ]
        );
    }

    /// Comments and layout are no part of a body; texts in quotes and operators are.
    #[test]
    fn a_body_is_compared_without_comments_and_layout() {
        let rust = |body: &str| {
            let t = tests_in("a.rs", &format!("#[test]\nfn a() {{ {body} }}\n"));
            t.found[0].body.clone()
        };
        let one = rust(r#"check(a && b, "x  y");"#);
        assert_eq!(
            rust("// why\n check(\n  a /* so */\n && b,\n \"x  y\",\n );"),
            one
        );
        assert_ne!(rust(r#"check(a && b, "x y");"#), one);
        assert_ne!(rust(r#"check(a & &b, "x  y");"#), one);

        let qml = |body: &str| {
            let text = format!("TestCase {{\n  function test_a() {{\n{body}\n  }}\n}}\n");
            tests_in("tst_a.qml", &text).found[0].body.clone()
        };
        let one = qml("    open('http://a')\n    go()");
        assert_eq!(
            qml("  // why\n  open('http://a') // so\n\n  /* and\n so */\n  go()"),
            one
        );
        assert_ne!(qml("    open('http://b')\n    go()"), one);
    }

    #[test]
    fn qml_tests_are_read_with_their_data() {
        let src = r##"
// function test_in_a_comment() {
TestCase {
    function helper() { return "function test_in_a_text() {" }
    function test_one() { return /[/{]\/"/.test('{') / 2 }
    function test_two_data() {
        return [1]
    }
    function test_two(row) {
        compare(`}
    }`, row)
    }
}
TestCase {
    function test_two() {}
}
"##;
        let none = String::new();
        assert_eq!(
            read("ui/tst_a.qml", src),
            [
                ("test_one".to_string(), none.clone()),
                (
                    "test_two".into(),
                    "function test_two_data() {\nreturn [1]\n}".into()
                ),
                ("test_two".into(), none),
            ]
        );
    }

    #[test]
    fn what_cannot_be_read_for_certain_is_said() {
        for (path, text) in [
            ("a.rs", "#[test]\nfn a() {\n"),
            ("a.rs", "fn a() {}}\n"),
            ("a.rs", "#[test]\nstruct A {}\n"),
            ("a.rs", "macro_rules! m { () => { #[test] fn a() {} }; }\n"),
            // A data function without its test, a test whose brace stands elsewhere, and a file
            // whose braces don't match.
            ("tst_a.qml", "T {\n  function test_a_data() {\n  }\n}\n"),
            ("tst_a.qml", "T {\n  function test_a() {\n    }\n}\n"),
            ("tst_a.qml", "T {\n  function test_a() {\n  }\n"),
        ] {
            assert_eq!(tests_in(path, text).unread, [path], "{text}");
        }
    }

    #[test]
    fn tests_of_one_name_are_paired_one_to_one() {
        let t = |path: &str, body: &str| TestFn {
            name: "a".into(),
            path: path.into(),
            attrs: String::new(),
            body: body.into(),
        };
        let tests = |found: &[TestFn]| Tests {
            found: found.to_vec(),
            unread: vec![],
        };
        // Two in one file, in two modules: the unchanged one is its own partner, so the other
        // one moved.
        let c = compare(
            &tests(&[t("x.rs", "1"), t("x.rs", "2")]),
            &tests(&[t("y.rs", "1"), t("x.rs", "2")]),
        );
        assert_eq!(c.moved, [(t("x.rs", "1"), t("y.rs", "1"))]);
        assert_eq!((c.removed, c.moved_changed), (vec![], vec![]));
        // Two that were the same, and one is left: the other one is gone.
        let c = compare(
            &tests(&[t("x.rs", "1"), t("y.rs", "1")]),
            &tests(&[t("z.rs", "1")]),
        );
        assert_eq!((c.moved.len(), c.removed), (1, vec![t("y.rs", "1")]));
    }

    /// An `ignore` counts when the test didn't have that very one, and only in an attribute.
    #[test]
    fn a_test_is_switched_off_by_a_new_ignore() {
        let off = |old: &str, new: &str| {
            let tests = |attrs: &str| tests_in("a.rs", &format!("{attrs}\n#[test]\nfn a() {{}}\n"));
            !compare(&tests(old), &tests(new)).switched_off.is_empty()
        };
        assert!(off("", "#[ignore]"));
        assert!(off("#[cfg(x)]", "#[cfg(x)]\n#[cfg_attr(windows, ignore)]"));
        assert!(off("#[ignore = \"desktop\"]", "#[ignore = \"flaky\"]"));
        assert!(!off(
            "#[ignore = \"desktop\"]",
            "#[ignore = \"desktop\"]\n#[cfg(x)]"
        ));
        assert!(!off("#[ignore]", ""));
        assert!(!off("", "#[should_panic(expected = \"ignore\")]"));
    }

    /// On the real list, so a move of that file shows here.
    #[test] // spec: QA-021
    fn an_event_kind_taken_off_the_list_is_named() {
        let path = "crates/lil-core/tests/event_registry.rs";
        let list = include_str!("../../../lil-core/tests/event_registry.rs").replace("\r\n", "\n");
        let row = "    (\"jobs\", \"queue\"),\n";
        assert_eq!(list.matches(row).count(), 1);
        assert_eq!(
            report(&[(path, &list)], &[(path, &list.replace(row, ""))]),
            "Warning: an event kind was taken off the list of all kinds ever declared: (\"jobs\", \"queue\")"
        );
        // One that only changed its place, and a new one, cost nothing.
        let sorted = list.replace(row, "").replace(
            "    (\"jobs\", \"job\"),\n",
            &format!("{row}    (\"jobs\", \"new\"),\n    (\"jobs\", \"job\"),\n"),
        );
        assert_eq!(report(&[(path, &list)], &[(path, &sorted)]), CLEAN);
    }
}
