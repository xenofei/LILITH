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
//! a `test_<name>_data` function beside it belongs to it, as its `attrs`. A `skip(` in it and a
//! plain `when: false` on its test case switch it off, as an `ignore` does a Rust test; a
//! `skip(` in a helper or in `init` isn't seen. Comments and layout
//! don't count, all attributes and all texts in quotes do.
//!
//! **A test that changed where it stands** is counted, and named when it now does nothing
//! ([`idle`]) or another list names it. Whether what it checks became less isn't judged. Another
//! layout is no change; in QML a line that was wrapped differently is one.
//!
//! **What can't be read is said** ([`Tests::unread`]): a file with a test that has no plain
//! function (its name comes from a macro, say), a test inside a `macro_rules!`, a data function
//! without its test, or braces that don't match up.
//!
//! **Whether a test still runs** is told from the text: the conditions it stands under
//! ([`conditions`]: on itself, the modules around it, its file and the `mod` lines that lead
//! there), whether anything leads to its file ([`reach`]), and whether it stands in a macro call
//! or a block. `proptest!` is the one macro known to run its tests. The first two are looked at
//! for the files that the change doesn't touch as well: a `mod` line, a manifest or a CMake list
//! elsewhere decides them ([`add_untouched`]).
//!
//! **What this doesn't show:** whether a condition holds; whether a helper, a constant or a
//! setting around the test means something else at its new place; and that one of several programs
//! that share a file no longer takes it up. See [`reach`] for what it doesn't follow.

mod reach;

use super::fix_check::{Lexed, Texts, git, lex, texts_at};
use anyhow::{Context, Result, bail};
use reach::Ways;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::path::Path;

/// One test function.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct TestFn {
    pub name: String,
    /// The file it stands in, repo-relative.
    pub path: String,
    /// All attributes of a Rust test; the data function of a QML test.
    pub attrs: String,
    /// The function without its comments and layout.
    pub body: String,
    /// The modules around a Rust test in its file, `a::b`.
    pub module: String,
    /// The [`conditions`] in its file that a Rust test stands under.
    pub conditions: BTreeSet<String>,
    /// What skips a QML test: each `skip(…)` in it, and its test case's `when: false`.
    pub skips: Vec<String>,
    /// Whether a Rust test stands in a macro call or a block, where nothing says that it runs.
    pub enclosed: bool,
}

/// The tests of some files.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Tests {
    pub found: Vec<TestFn>,
    /// The files with a test that couldn't be read for certain.
    pub unread: Vec<String>,
    /// The files read, repo-relative.
    pub files: BTreeSet<String>,
    /// How each file that runs is reached at that commit; `None` when nobody looked.
    pub ways: Option<Ways>,
}

/// What became of the tests ([`compare`]). Pairs are `(before, after)`.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Compared {
    pub removed: Vec<TestFn>,
    pub moved: Vec<(TestFn, TestFn)>,
    pub moved_changed: Vec<(TestFn, TestFn)>,
    /// The tests that do nothing any more ([`idle`]) and did before, moved or not, with how.
    pub silenced: Vec<(TestFn, TestFn, &'static str)>,
    /// The tests that changed in another way in their file and module, and that no list below
    /// names.
    pub changed: Vec<TestFn>,
    /// The tests, as they are now, with an `ignore` that they didn't have before.
    pub switched_off: Vec<TestFn>,
    /// The tests that stand under conditions they didn't stand under before, with those.
    pub restricted: Vec<(TestFn, BTreeSet<String>)>,
    /// The tests in a file that nothing leads to: they moved there, or something did before.
    pub unreached: Vec<TestFn>,
    /// The tests in a macro call or a block that didn't stand in one before.
    pub enclosed: Vec<TestFn>,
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
        let file = read_rust(path, text);
        (file.tests, file.all_read)
    };
    Tests {
        found,
        unread: if all_read { vec![] } else { vec![path.into()] },
        files: BTreeSet::from([path.into()]),
        ways: None,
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
            all.add(tests_in(
                path,
                text.with_context(|| format!("no text for {blob}"))?,
            ));
        }
        Ok(all)
    };
    Ok((read(&old)?, read(&new)?))
}

/// What became of the tests between the merge base of `base` and `head`, and `head`.
pub(super) fn compared(repo: &Path, base: &str, head: &str) -> Result<Compared> {
    let (mut old, mut new) = changed_tests(repo, base, head)?;
    let merge_base = git(repo, &["merge-base", base, head])?;
    old.ways = Some(ways_at(repo, String::from_utf8_lossy(&merge_base).trim())?);
    new.ways = Some(ways_at(repo, head)?);
    add_untouched(&mut old, &mut new, &|paths| texts_of(repo, head, paths))?;
    Ok(compare(&old, &new))
}

/// Adds, on both sides, the tests of the files that the change doesn't touch but that it leaves
/// without a way, or with new conditions on it; `read` gives texts at the head.
fn add_untouched(
    old: &mut Tests,
    new: &mut Tests,
    read: &dyn Fn(&[&str]) -> Result<Texts>,
) -> Result<()> {
    let (Some(before), Some(after)) = (&old.ways, &new.ways) else {
        return Ok(());
    };
    let lost = |(path, was): &(&String, &Vec<_>)| {
        let is = after.get(*path);
        is.is_none_or(|is| !new_conditions(was, is).is_empty())
            && !old.files.contains(*path)
            && !new.files.contains(*path)
            && (path.ends_with(".rs") || is_qml_test(path))
    };
    let lost: BTreeSet<&str> = before
        .iter()
        .filter(lost)
        .map(|(p, _)| p.as_str())
        .collect();
    for (path, text) in read(&Vec::from_iter(lost))? {
        let text = text.unwrap_or_default();
        old.add(tests_in(&path, &text));
        new.add(tests_in(&path, &text));
    }
    Ok(())
}

/// The ways to the files that run at the commit `rev` ([`reach`]).
fn ways_at(repo: &Path, rev: &str) -> Result<Ways> {
    let listed = git(repo, &["ls-tree", "-r", "--name-only", "-z", rev, "--"])?;
    let listed = String::from_utf8_lossy(&listed);
    // A name with a line break can't be asked for below.
    let files = listed.split('\0').filter(|f| !f.contains('\n')).collect();
    reach::ways(&files, &|paths| texts_of(repo, rev, paths))
}

/// The texts of some files at the commit `rev`, by path.
fn texts_of(repo: &Path, rev: &str, paths: &[&str]) -> Result<Texts> {
    let object = |path: &str| format!("{rev}:{path}");
    let mut texts = texts_at(repo, &Vec::from_iter(paths.iter().map(|p| object(p))))?;
    let text = |path: &&str| Some((path.to_string(), texts.remove(&object(path))?));
    Ok(paths.iter().filter_map(text).collect())
}

/// Pairs the tests one to one by name: in the same file, else in another one; in the same file
/// first those in the same module, and each time the unchanged ones first. A test left over was
/// removed, so a renamed one counts as removed.
pub(super) fn compare(old: &Tests, new: &Tests) -> Compared {
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, t) in new.found.iter().enumerate() {
        by_name.entry(&t.name).or_default().push(i);
    }
    let same = |a: &TestFn, b: &TestFn| {
        a.body == b.body && (a.attrs == b.attrs || telling_attrs(a) == telling_attrs(b))
    };
    let in_place = |o: &TestFn, n: &TestFn| n.path == o.path && n.module == o.module;
    // The old test's index by the new one's, and the other way round.
    let mut before: Vec<Option<usize>> = vec![None; new.found.len()];
    let mut after: Vec<Option<usize>> = vec![None; old.found.len()];
    // Whether the two stand in the same file and module, and whether nothing in them changed.
    let rounds = [
        (true, true, true),
        (true, true, false),
        (true, false, true),
        (true, false, false),
        (false, false, true),
        (false, false, false),
    ];
    for (same_file, same_module, unchanged) in rounds {
        for (i, o) in old.found.iter().enumerate() {
            if after[i].is_some() {
                continue;
            }
            let named = by_name.get(o.name.as_str()).map_or(&[][..], |v| v);
            after[i] = named.iter().copied().find(|&j| {
                let n = &new.found[j];
                before[j].is_none()
                    && (!same_file || n.path == o.path)
                    && (!same_module || n.module == o.module)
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
            Some(n) if same(o, n) => {
                if n.path != o.path {
                    out.moved.push((o.clone(), n.clone()));
                }
            }
            Some(n) => match idle(n).filter(|how| idle(o) != Some(how)) {
                Some(how) => out.silenced.push((o.clone(), n.clone(), how)),
                None if in_place(o, n) => out.changed.push(n.clone()),
                None => out.moved_changed.push((o.clone(), n.clone())),
            },
        }
    }
    for (n, i) in new.found.iter().zip(before) {
        let o = i.map(|i| &old.found[i]);
        let had = o.map(ignores).unwrap_or_default();
        let has = ignores(n);
        let count = |all: &[String], one| all.iter().filter(|a| *a == one).count();
        if has.iter().any(|a| count(&has, a) > count(&had, a)) {
            out.switched_off.push(n.clone());
        }
        if n.enclosed && !o.is_some_and(|o| o.enclosed) {
            out.enclosed.push(n.clone());
        }
        let Some(o) = o else { continue };
        if !new.reaches(&n.path) && (n.path != o.path || old.reaches(&o.path)) {
            out.unreached.push(n.clone());
        }
        let added = new_conditions(&old.conditions_on(o), &new.conditions_on(n));
        if !added.is_empty() {
            out.restricted.push((n.clone(), added));
        }
    }
    let named = |t: &TestFn| {
        let restricted = out.restricted.iter().map(|(t, _)| t);
        let lists = out.switched_off.iter().chain(&out.enclosed);
        lists
            .chain(&out.unreached)
            .chain(restricted)
            .any(|n| n == t)
    };
    let changed = std::mem::take(&mut out.changed);
    out.changed = changed.into_iter().filter(|t| !named(t)).collect();
    out.unread = old.unread.iter().chain(&new.unread).cloned().collect();
    out.unread.sort();
    out.unread.dedup();
    out
}

impl Tests {
    /// Adds the tests of other files.
    fn add(&mut self, more: Tests) {
        self.found.extend(more.found);
        self.unread.extend(more.unread);
        self.files.extend(more.files);
    }

    fn reaches(&self, path: &str) -> bool {
        self.ways.as_ref().is_none_or(|w| w.contains_key(path))
    }

    /// All conditions on a test of these, once for each way that leads to its file.
    fn conditions_on(&self, test: &TestFn) -> Vec<BTreeSet<String>> {
        match self.ways.as_ref().and_then(|w| w.get(&test.path)) {
            Some(ways) => ways.iter().map(|way| way | &test.conditions).collect(),
            None => vec![test.conditions.clone()],
        }
    }
}

/// The conditions that are new on the way with the fewest new ones, from one of `old`. An old way
/// with all the conditions of another one and more says nothing: the freer one led there too.
fn new_conditions(old: &[BTreeSet<String>], new: &[BTreeSet<String>]) -> BTreeSet<String> {
    let freest = |way: &&BTreeSet<String>| !old.iter().any(|o| o != *way && o.is_subset(way));
    let old = Vec::from_iter(old.iter().filter(freest));
    let added = new.iter().flat_map(|n| old.iter().map(move |o| n - *o));
    added.min_by_key(BTreeSet::len).unwrap_or_default()
}

/// The attributes of a Rust test that hold the word `ignore` in code (`cfg_attr` ones too), or
/// what skips a QML test.
fn ignores(t: &TestFn) -> Vec<String> {
    if is_qml_test(&t.path) {
        return t.skips.clone();
    }
    let tokens = tokens(&lex(&t.attrs));
    let mut all = attributes(&tokens);
    all.retain(|a| a.iter().any(|t| t.text == "ignore"));
    all.into_iter().map(join).collect()
}

/// What a test's attributes say of running it, so without those for lints and the docs.
fn telling_attrs(t: &TestFn) -> Vec<String> {
    if is_qml_test(&t.path) {
        return vec![t.attrs.clone()];
    }
    let tokens = tokens(&lex(&t.attrs));
    let mut all = attributes(&tokens);
    all.retain(|a| {
        let name = a.first().map_or("", |t| &t.text);
        !matches!(
            name,
            "allow" | "expect" | "warn" | "deny" | "forbid" | "doc"
        )
    });
    all.into_iter().map(join).collect()
}

/// How a test shows nothing when it passes, if that is plain: it holds no code (an `Ok(())` that
/// its type asks for is none), its first statement is a `return` of nothing, or it is to panic.
fn idle(t: &TestFn) -> Option<&'static str> {
    let qml = is_qml_test(&t.path);
    let lexed = if qml { lex_js(&t.body) } else { lex(&t.body) };
    let tokens = tokens(&lexed);
    let mut open = 0;
    while !is(&tokens, open, "{") {
        open = close(&tokens, open).unwrap_or(open) + 1;
        tokens.get(open)?;
    }
    let body = &tokens[open + 1..tokens.len() - 1];
    let nothing = |t: &Token| matches!(t.text.as_str(), ";" | "{" | "}" | "(" | ")" | "Ok");
    if body.iter().all(nothing) {
        return Some("has no code any more");
    }
    if is(body, 0, "return") {
        let line_ends = |to: usize| lexed[body[0].at..to].iter().any(|(ch, _)| *ch == '\n');
        let value = body[1..].iter().take_while(|t| t.text != ";");
        if body.get(1).is_none_or(|t| line_ends(t.at)) || value.into_iter().all(nothing) {
            return Some("returns before it does anything");
        }
    }
    let attrs = self::tokens(&lex(&t.attrs));
    let panics = !qml
        && attributes(&attrs)
            .iter()
            .any(|a| a.iter().any(|t| t.text == "should_panic"));
    panics.then_some("passes only when it panics (`should_panic`)")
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

/// What each of a run of attributes `#[…]` holds between its brackets.
fn attributes(tokens: &[Token]) -> Vec<&[Token]> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(end) = close(tokens, i + 1) {
        out.push(&tokens[i + 2..end]);
        i = end + 1;
    }
    out
}

/// The conditions among some attributes: each `cfg(…)`, and each `cfg_attr(…)` that adds one or
/// names a module's file. Plain `cfg(test)` is none.
fn conditions(attributes: &[&[Token]]) -> Vec<String> {
    let has = |a: &[Token], word| a.iter().any(|t| t.text == word);
    let on_condition = attributes.iter().filter(|a| match a[..] {
        [ref first, ..] if first.text == "cfg_attr" => has(a, "cfg") || has(a, "path"),
        [ref first, ..] => first.text == "cfg",
        [] => false,
    });
    on_condition
        .map(|a| a.iter().map(|t| t.text.as_str()).collect())
        .filter(|text: &String| text != "cfg(test)")
        .collect()
}

/// What a Rust file holds.
#[derive(Default)]
struct RustFile {
    tests: Vec<TestFn>,
    mods: Vec<ModLine>,
    /// Whether every test in it could be read.
    all_read: bool,
}

/// A line `mod <name>;` that stands in no macro call and no block.
struct ModLine {
    name: String,
    /// The modules around it in its file.
    within: Vec<String>,
    /// The file that `#[path = "…"]` names.
    file: Option<String>,
    conditions: BTreeSet<String>,
}

/// Something with brackets around the place that is read.
#[derive(Default)]
struct Around {
    /// The name of a module.
    module: Option<String>,
    /// Whether it is something else than the file, a module or a `proptest!`.
    encloses: bool,
    conditions: Vec<String>,
}

/// What opens at the bracket at `i`, when the last attributes read stand at `attrs`.
fn opened(tokens: &[Token], i: usize, attrs: &Range<usize>) -> Around {
    let before = |n: usize, text| i >= n && is(tokens, i - n, text);
    let is_module = is(tokens, i, "{") && before(2, "mod");
    if !is_module && !(before(1, "!") && before(2, "proptest")) {
        return Around {
            encloses: true,
            ..Around::default()
        };
    }
    Around {
        module: is_module.then(|| tokens[i - 1].text.clone()),
        encloses: false,
        conditions: conditions(&attributes_on(tokens, i, attrs)),
    }
}

/// The attributes at `attrs` when they stand on the item that `i` is part of: no other item ends
/// between them.
fn attributes_on<'t>(tokens: &'t [Token], i: usize, attrs: &Range<usize>) -> Vec<&'t [Token]> {
    let ends = |t: &Token| matches!(t.text.as_str(), "{" | "}" | ";");
    if tokens[attrs.end..i].iter().any(ends) {
        return Vec::new();
    }
    attributes(&tokens[attrs.clone()])
}

/// Reads a Rust file.
fn read_rust(path: &str, text: &str) -> RustFile {
    let tokens = tokens(&lex(text));
    let mut out = RustFile {
        all_read: braces_match(&tokens),
        ..RustFile::default()
    };
    // Where the `macro_rules!` being read ends.
    let mut macro_end = 0;
    // The file itself, and what stands around the place being read, from the outside in.
    let mut around = vec![Around::default()];
    // The last attributes read.
    let mut attrs = 0..0;
    let mut i = 0;
    while i < tokens.len() {
        if is(&tokens, i, "macro_rules") && is(&tokens, i + 1, "!") {
            macro_end = close(&tokens, i + 3).unwrap_or(tokens.len());
        }
        // `#![…]` stands on what is around it.
        if is(&tokens, i, "#")
            && is(&tokens, i + 1, "!")
            && let Some(end) = close(&tokens, i + 2)
        {
            if let Some(innermost) = around.last_mut() {
                let found = conditions(&[&tokens[i + 3..end]]);
                innermost.conditions.extend(found);
            }
            i = end + 1;
            continue;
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
        let enclosed = around.iter().any(|a| a.encloses);
        let modules = around.iter().filter_map(|a| a.module.clone());
        let on_all = around.iter().flat_map(|a| a.conditions.iter().cloned());
        if i == from {
            match tokens[i].text.as_str() {
                "{" | "(" | "[" => around.push(opened(&tokens, i, &attrs)),
                "}" | ")" | "]" if around.len() > 1 => {
                    around.pop();
                }
                "mod" if is(&tokens, i + 2, ";") && !enclosed => {
                    let on_it = attributes_on(&tokens, i, &attrs);
                    let path = on_it.iter().flat_map(|a| a.windows(3)).find_map(|w| {
                        let named = w[0].text == "path" && w[1].text == "=";
                        named.then(|| w[2].text.trim_matches('"').to_string())
                    });
                    out.mods.push(ModLine {
                        name: tokens[i + 1].text.clone(),
                        within: modules.collect(),
                        file: path,
                        conditions: on_all.chain(conditions(&on_it)).collect(),
                    });
                }
                _ => {}
            }
            i += 1;
            continue;
        }
        attrs = from..i;
        if !is_test {
            continue;
        }
        // The scan goes on inside the function, so a test in it is looked at too.
        match function(&tokens, i).filter(|_| i >= macro_end) {
            Some((name, end)) => out.tests.push(TestFn {
                name,
                path: path.into(),
                attrs: join(&tokens[from..i]),
                body: join(&tokens[i..=end]),
                module: modules.collect::<Vec<_>>().join("::"),
                conditions: on_all
                    .chain(conditions(&attributes(&tokens[from..i])))
                    .collect(),
                enclosed,
                skips: Vec::new(),
            }),
            None => out.all_read = false,
        }
    }
    out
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
        let within = (i..tokens.len()).take_while(|&j| tokens[j].at <= end);
        let skip = |j| Some(join(&tokens[j..=close(&tokens, j + 1)?]));
        let mut skips = Vec::from_iter(
            within
                .filter(|&j| is(&tokens, j, "skip") && is(&tokens, j + 1, "("))
                .filter_map(skip),
        );
        if scope.is_some_and(|open| never_runs(&tokens, open)) {
            skips.push("when: false".into());
        }
        let test = TestFn {
            name: name.into(),
            path: path.into(),
            body,
            skips,
            ..TestFn::default()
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

/// Whether the QML object whose braces open at `open` has a plain `when: false` of its own.
fn never_runs(tokens: &[Token], open: usize) -> bool {
    let mut i = open + 1;
    while let Some(token) = tokens.get(i).filter(|t| t.text != "}") {
        if ["when", ":", "false"]
            .iter()
            .zip(i..)
            .all(|(t, i)| is(tokens, i, t))
        {
            // An operator after it would go on with the expression.
            let word = |t: &str| t.starts_with(|c: char| c.is_alphabetic() || c == '_');
            let next = tokens.get(i + 3).map_or("", |t| &t.text);
            return matches!(next, ";" | "}") || word(next);
        }
        i = match token.text.as_str() {
            "{" | "(" | "[" => close(tokens, i).unwrap_or(tokens.len()),
            _ => i,
        } + 1;
    }
    false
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
    use crate::dev::guard::{Protected, evaluate, render_plain, verdict};

    /// What the approval report says of a change from the files `old` to the files `new` (an
    /// empty text: no such file).
    pub(super) fn report(old: &[(&str, &str)], new: &[(&str, &str)]) -> String {
        let r = Repo::new();
        r.write("dev/protected-paths.txt", "never-touched.txt\n");
        r.write(MANIFEST.0, MANIFEST.1);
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

    const MANIFEST: (&str, &str) = ("Cargo.toml", "[package]\nname = \"x\"\n");

    /// The same without a repository, so without what it takes from the lines of the diff: `old`
    /// is a whole tree, but for its manifest, and `new` the files that differ afterwards.
    pub(super) fn said(old: &[(&str, &str)], new: &[(&str, &str)]) -> String {
        fn texts(files: &HashMap<&str, &str>, paths: &[&str]) -> Result<Texts> {
            let text = |p: &&str| Some((p.to_string(), Some(files.get(*p)?.to_string())));
            Ok(paths.iter().filter_map(text).collect())
        }
        let changed = |path: &str| new.iter().any(|(p, _)| *p == path);
        let side = |files: &HashMap<&str, &str>| {
            let mut all = Tests::default();
            for (path, text) in files.iter().filter(|(path, _)| changed(path)) {
                all.add(tests_in(path, text));
            }
            let paths = files.keys().copied().collect();
            all.ways = Some(reach::ways(&paths, &|paths| texts(files, paths)).unwrap());
            all
        };
        let mut files = HashMap::from([MANIFEST]);
        files.extend(old.iter().copied());
        let mut before = side(&files);
        files.extend(new.iter().copied());
        let mut after = side(&files);
        add_untouched(&mut before, &mut after, &|paths| texts(&files, paths)).unwrap();
        let tests = compare(&before, &after);
        let protected = Protected::parse("never-touched.txt").unwrap();
        render_plain(&evaluate(&protected, &[], &[], &tests, &[], &[]))
    }

    pub(super) const CLEAN: &str = "Nothing needs approval and nothing looks suspicious.";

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

    pub(super) const STAYS: &str = "#[test]\nfn stays() {\n    assert!(one());\n}\n";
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
                (
                    "tests/a.rs",
                    &format!("#[path = \"a/part.rs\"]\nmod part;\n\n{STAYS}"),
                ),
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
            "Nothing needs approval.\nMoved to another file without a change: 2 tests, and 1 lines with a sleep, a retry or a lint suppression.\n- `tests/a/part.rs`: 2 tests"
        );
    }

    #[test] // spec: QA-021
    fn a_test_that_changed_in_another_module_of_its_file_is_named() {
        let within = |module: &str, body: &str| {
            format!("mod {module} {{\n    #[test]\n    fn works() {{{body}}}\n}}\n")
        };
        let path = "tests/a.rs";
        let of = |old: &str, new: &str| said(&[(path, old)], &[(path, new)]);
        assert_eq!(
            of(&within("a", " check(); "), &within("b", " check(1); ")),
            "Warning: a test moved and changed: `works`, from `tests/a.rs` (module `a`) to `tests/a.rs` (module `b`)"
        );
        assert_eq!(
            of(&within("a", " check(); "), &within("b", "")),
            "Warning: the test `works` in `tests/a.rs` (module `b`) now has no code any more, and it moved there from `tests/a.rs` (module `a`)"
        );
        // Only the module or only the content changed.
        assert_eq!(
            of(&within("a", " check(); "), &within("b", " check(); ")),
            CLEAN
        );
        assert_eq!(
            of(&within("a", " check(); "), &within("a", " check(1); ")),
            "Nothing needs approval.\nChanged where they stand: 1 tests.\n- `tests/a.rs`: 1 tests"
        );
        // The one that is gone is named, and the one that stayed and changed is counted.
        assert_eq!(
            of(
                &(within("a", " one(); ") + &within("b", " two(); ")),
                &within("b", " three(); ")
            ),
            "Warning: a test was removed in `tests/a.rs`: works\nChanged where they stand: 1 tests.\n- `tests/a.rs`: 1 tests"
        );
    }

    #[test] // spec: QA-021
    fn a_test_that_changed_on_its_move_is_named() {
        let changed = |name: &str| {
            format!(
                "Warning: a test moved and changed: `{name}`, from `tests/a.rs` to `tests/a/part.rs`"
            )
        };
        let one = "Moved to another file without a change: 1 tests, and 1 lines with a sleep, a retry or a lint suppression.\n- `tests/a/part.rs`: 1 tests";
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
                format!(
                    "{}\nWarning: tests in `tests/a/part.rs` now stand under `cfg(any())`, which they didn't before: sleeps\n{one}",
                    changed("sleeps")
                )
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
            body: body.into(),
            ..TestFn::default()
        };
        let tests = |found: &[TestFn]| Tests {
            found: found.to_vec(),
            ..Tests::default()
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

    /// The file `tests/a.rs` before and after.
    fn in_place(old: &str, new: &str) -> String {
        said(&[("tests/a.rs", old)], &[("tests/a.rs", new)])
    }

    const EMPTY: &str = "has no code any more";
    const RETURNS: &str = "returns before it does anything";
    const PANICS: &str = "passes only when it panics (`should_panic`)";

    #[test] // spec: QA-021
    fn a_test_that_does_nothing_any_more_is_named_where_it_stands() {
        let test = |attrs: &str, body: &str| format!("{attrs}#[test]\nfn works() {{\n{body}\n}}\n");
        let works = test("", "assert!(two());");
        for (new, how) in [
            (test("", ""), EMPTY),
            (test("", "// assert!(two());"), EMPTY),
            (test("", "{};"), EMPTY),
            (
                "#[test]\nfn works() -> Result<()> {\n    Ok(())\n}\n".into(),
                EMPTY,
            ),
            (test("", "return;"), RETURNS),
            (test("", "return;\nassert!(two());"), RETURNS),
            (
                "#[test]\nfn works() -> Result<()> {\n    return Ok(());\n}\n".into(),
                RETURNS,
            ),
            (test("#[should_panic]\n", "assert!(two());"), PANICS),
            (
                test(
                    "#[cfg_attr(windows, should_panic(expected = \"a\"))]\n",
                    "assert!(two());",
                ),
                PANICS,
            ),
        ] {
            assert_eq!(
                in_place(&works, &new),
                format!("Warning: the test `works` in `tests/a.rs` now {how}"),
                "{new}"
            );
            // It did so before.
            assert_eq!(in_place(&new, &new.replace("fn", "\nfn")), CLEAN);
            // One line says where it came from too.
            assert_eq!(
                said(
                    &[("tests/a.rs", &works)],
                    &[("tests/a.rs", "\n"), ("tests/b.rs", &new)]
                ),
                format!(
                    "Warning: the test `works` in `tests/b.rs` now {how}, and it moved there from `tests/a.rs`"
                )
            );
        }
    }

    #[test] // spec: QA-021
    fn a_qml_test_that_does_nothing_any_more_is_named_where_it_stands() {
        let path = "ui/tst_a.qml";
        let list = ("ui/CMakeLists.txt", "t(tst_*.qml)\n");
        let case = |body: &str| {
            format!("TestCase {{\n    function test_a() {{\n        {body}\n    }}\n}}\n")
        };
        let change = |new: &str| {
            said(
                &[list, (path, &case("verify(two())"))],
                &[(path, &case(new))],
            )
        };
        for (new, how) in [
            ("", EMPTY),
            ("/* verify(two()) */", EMPTY),
            ("return", RETURNS),
            ("return; verify(two())", RETURNS),
            ("return\n        verify(two())", RETURNS),
        ] {
            assert_eq!(
                change(new),
                format!("Warning: the test `test_a` in `{path}` now {how}"),
                "{new}"
            );
        }
        // This one still does what it says.
        assert_eq!(
            change("return verify(two())"),
            format!(
                "Nothing needs approval.\nChanged where they stand: 1 tests.\n- `{path}`: 1 tests"
            )
        );
    }

    #[test] // spec: QA-021
    fn tests_that_changed_where_they_stand_are_counted_by_file() {
        let test = |name: &str, attrs: &str, body: &str| {
            format!("{attrs}#[test]\nfn {name}() {{\n    {body}\n}}\n")
        };
        let counted =
            "Nothing needs approval.\nChanged where they stand: 1 tests.\n- `tests/a.rs`: 1 tests";
        let works = test("works", "", "a(); assert!(two());");
        for new in [
            test("works", "", "a();"),
            test("works", "", "if false { a(); assert!(two()); }"),
            test("works", "", "return checked(two());"),
            test("works", "", "a(); return;"),
            works.replace("#[test]", "#[tokio::test]"),
        ] {
            assert_eq!(in_place(&works, &new), counted, "{new}");
        }
        // Neither a comment, the layout nor an attribute for the compiler's lints or the docs.
        for new in [
            test("works", "", "a(); // why\n\n    assert!( two() );")
                .replace("#[test]", "#[test] // spec: QA-1"),
            test(
                "works",
                "#[allow(dead_code)]\n#[doc = \"why\"]\n#[expect(unused)]\n",
                "a(); assert!(two());",
            ),
        ] {
            assert_eq!(in_place(&works, &new), CLEAN, "{new}");
        }
        // Another line names these already.
        for attr in ["#[ignore]\n", "#[cfg(any())]\n"] {
            let text = in_place(&works, &test("works", attr, "assert!(one());"));
            assert!(
                text.starts_with("Warning") && text.lines().count() == 1,
                "{text}"
            );
        }
        // Beside one that moved, and one in another file.
        let gone = test("gone", "", "b();");
        let text = said(
            &[
                ("tests/a.rs", &format!("{works}{gone}")),
                ("tests/b.rs", &works),
            ],
            &[
                ("tests/a.rs", &test("works", "", "c();")),
                (
                    "tests/b.rs",
                    &format!("{}{gone}", test("works", "", "d();")),
                ),
            ],
        );
        assert_eq!(
            text,
            "Nothing needs approval.\nMoved to another file without a change: 1 tests, and 0 lines with a sleep, a retry or a lint suppression.\n- `tests/b.rs`: 1 tests\nChanged where they stand: 2 tests.\n- `tests/a.rs`: 1 tests\n- `tests/b.rs`: 1 tests"
        );
    }

    /// A `skip(` or its test case's `when: false`, each when it wasn't there before.
    #[test] // spec: QA-021
    fn a_qml_test_is_switched_off_by_a_new_skip_or_when_false() {
        let case = |head: &str, body: &str| {
            format!(
                "Item {{\nTestCase {{\n    {head}\n    function test_a() {{\n        {body}\n    }}\n}}\nTestCase {{\n    function test_b() {{\n    }}\n}}\n}}\n"
            )
        };
        let path = "ui/tst_a.qml";
        let list = ("ui/CMakeLists.txt", "t(tst_*.qml)\n");
        let change = |old: (&str, &str), new: (&str, &str)| {
            let (old, new) = (case(old.0, old.1), case(new.0, new.1));
            said(&[list, (path, &old)], &[(path, &new)])
        };
        let off = format!("Warning: a test was switched off in `{path}`: test_a");
        let slow = "if (slow) skip(\"slow by \" + ms(late))";
        for (old, new) in [
            (("", "go()"), ("", "skip(\"later\")\n        go()")),
            (("", "go()"), ("", slow)),
            (("", slow), ("", "skip()\n        go()")),
            (("", "skip(a)"), ("", "skip(a); skip(a)")),
            (("", "go()"), ("when: false", "go()")),
            (
                ("when: windowShown", "go()"),
                ("when: false; name: \"a\"", "go()"),
            ),
        ] {
            assert_eq!(change(old, new), off, "{new:?}");
        }
        for (old, new) in [
            (
                ("", slow),
                ("", "go(); if (slow) skip( \"slow by \" + ms(late) ) // so"),
            ),
            (("", slow), ("", "go()")),
            (("when: false", "go()"), ("when:  false", "go(1)")),
            (
                ("", "go()"),
                ("", "go(\"skip(\", skip, skipped(1)) // skip(a)"),
            ),
            // Not a plain `false`, or not the test case's.
            (("", "go()"), ("when: false || shown", "go()")),
            (("", "go()"), ("when: falsey", "go()")),
            (("", "go()"), ("Binding { when: false }", "go()")),
        ] {
            let text = change(old, new);
            assert!(!text.contains("Warning"), "{new:?}: {text}");
        }
        // Moved into a test case that never runs.
        let (from, to) = (case("", "go()"), case("when: false", "go()"));
        let text = said(
            &[list, (path, &from)],
            &[(path, "\n"), ("ui/tst_c.qml", &to)],
        );
        assert!(
            text.starts_with("Warning: a test was switched off in `ui/tst_c.qml`: test_a\nMoved"),
            "{text}"
        );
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
