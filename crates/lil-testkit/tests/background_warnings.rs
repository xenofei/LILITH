//! Build check 4, the background-warning scan (QA-122, QA-106; spec Appendix M "The build
//! checks"; plan DF Task 5).
//!
//! In the production source of `crates/lil-core/src`, `crates/lil-qt/src` and
//! `crates/lil-mcp/src` ([`DIRS`]; `#[cfg(test)]` modules and the files of out-of-line ones are
//! left out, as [`diagnostics_allow::production_sources`] cuts them), every warning or error
//! the code logs is one of:
//! - **reported:** its block also reports to Diagnostics, so the failure becomes a finding;
//! - **answered:** it carries the field `answered = true`, because it is logged beside an error
//!   the call returns, and that error is the record (checked by
//!   [`answered_field_is_only_used_beside_an_error_return`]);
//! - **bare**, and counted in its file's `background-warning` row of the allow list
//!   (`dev/diagnostics-allow.toml`), whose count must equal the file's bare sites exactly.
//!
//! **What is a site.** The scan reads the source with its comments, string literals (raw and
//! byte strings included) and character literals blanked out, so text in them is never a site
//! and their braces never move a block. A site is a macro call `warn!`, `error!` (under any
//! path: `tracing::warn!`, a bare `warn!` after `use tracing::warn`, `log::error!`) or an
//! `event!` whose arguments name `Level::WARN` or `Level::ERROR`, with `(`, `[` or `{`
//! after the `!`. A macro whose name only ends so (`my_warn!`) is not one.
//!
//! **The same block** is the innermost `{ … }` that holds the macro call: from the nearest `{`
//! before it that nothing closes in between, to the `}` that closes that `{`.
//!
//! **At the block's own level** means in the same block, before or after the macro call, but not
//! inside a block nested in it (an `if`, a `match`, a closure's braces).
//!
//! **Reported** means that at the block's own level there is a call `Diagnostics::report(`, `ErrorSink::report(`, `.report_error(` (any receiver), or
//! `.report(` on a receiver whose last name contains `diagnostics` or `sink` in any case
//! (`diagnostics.report(`, `self.diagnostics.report(`, `error_sink.report(`), or `report(`
//! through a path whose last part contains `diagnostics` in any case (`diagnostics::report(`,
//! `crate::diagnostics::report(`: an app's one reporting path, `lil_qt::diagnostics`). Plan DF
//! Task 9 adds `Diagnostics::report`; `ErrorSink::report_error` is the tools' error sink today.
//!
//! **Answered** means the macro's arguments hold the field `answered = true`. Such a site must
//! stand beside an error return: after the macro call, at the block's own level and not inside
//! any parentheses or brackets (a call's or a macro's arguments), there is
//! - an `Err(…)` that isn't a pattern (a pattern is an `Err(…)` followed, after any closing
//!   parentheses, by `=>`, `=` other than `==`, `|` or `if`), or
//! - the name `ErrorBody`, or `Outcome::Error`, the dispatcher's error outcome around an
//!   `ErrorBody`.
//!
//! So `warn!(answered = true, …); return Err(…);` passes, and so does a function whose tail is
//! `ErrorBody::new(…)`. An `Err` before the macro, one inside an `if` after it, and one in
//! arguments (`tx.send(Err(e))`, `matches!(r, Err(_))`, `queue(|o| finish(o, Err(x)))`) do not.

use std::collections::BTreeMap;

use lil_testkit::diagnostics_allow::{self, AllowRow};

/// The check's name in the allow list.
const CHECK: &str = "background-warning";

/// The production source the scan reads.
const DIRS: &[&str] = &[
    "crates/lil-core/src",
    "crates/lil-qt/src",
    "crates/lil-mcp/src",
];

/// The scan's own fixture: source files that are never compiled, each site marked with a
/// comment naming how the scan must read it.
const FIXTURE: &str = "crates/lil-testkit/tests/fixtures/background_warnings";

/// How a site is accounted for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Reported,
    Answered,
    Bare,
}

/// One warning or error the code logs.
#[derive(Debug)]
struct Site {
    /// 1-based.
    line: usize,
    way: Way,
    /// An error return after it in the same block (module docs); read for answered sites.
    error_return: bool,
}

#[test]
fn background_warnings_are_reported() {
    let rows = diagnostics_allow::read();
    let mut found = BTreeMap::new();
    let mut bare_lines: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for dir in DIRS {
        for (file, code) in diagnostics_allow::production_sources(dir) {
            let bare: Vec<usize> = sites(&code)
                .iter()
                .filter(|s| s.way == Way::Bare)
                .map(|s| s.line)
                .collect();
            found.insert(file.clone(), bare.len());
            bare_lines.insert(file, bare);
        }
    }
    let wrong = diagnostics_allow::mismatches(&rows, CHECK, &found);
    assert!(
        wrong.is_empty(),
        "a warning or error logged without a coded report beside it (QA-106): report it to \
         Diagnostics in its block, mark it `answered = true` when the call returns the error, or \
         count it in its file's row of {}:\n{}",
        diagnostics_allow::PATH,
        wrong
            .iter()
            .map(|w| {
                let file = w.split(':').next().unwrap_or_default();
                match bare_lines.get(file) {
                    Some(lines) if !lines.is_empty() => format!("{w}\n    bare at lines {lines:?}"),
                    _ => w.clone(),
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn answered_field_is_only_used_beside_an_error_return() {
    let mut misused = Vec::new();
    for dir in DIRS {
        for (file, code) in diagnostics_allow::production_sources(dir) {
            for s in sites(&code) {
                if s.way == Way::Answered && !s.error_return {
                    misused.push(format!("{file}:{}", s.line));
                }
            }
        }
    }
    assert!(
        misused.is_empty(),
        "`answered = true` is only for a warning logged beside an error the call returns: an \
         `Err(…)`, an `ErrorBody` or `Outcome::Error` after it in its block (not in a block \
         nested in it). These have none:\n{}",
        misused.join("\n")
    );
}

/// Every site of the fixture reads as its comment says, and every comment has its site.
#[test]
fn the_fixture_reads_as_marked() {
    let files = diagnostics_allow::production_sources(FIXTURE);
    let names: Vec<String> = files.iter().map(|(f, _)| f.clone()).collect();
    assert_eq!(
        names,
        [format!("{FIXTURE}/allowed.rs"), format!("{FIXTURE}/lib.rs")],
        "the out-of-line test module `more.rs` is left out"
    );
    let mut checked = 0;
    for (file, code) in &files {
        let by_line: BTreeMap<usize, Site> = sites(code).into_iter().map(|s| (s.line, s)).collect();
        let mut marked = 0;
        for (i, text) in code.lines().enumerate() {
            let Some((_, mark)) = text.rsplit_once("// ") else {
                continue;
            };
            let line = i + 1;
            let read = by_line.get(&line);
            let got = read.map(|s| match (s.way, s.error_return) {
                (Way::Reported, _) => "reported",
                (Way::Answered, true) => "answered",
                (Way::Answered, false) => "answered without an error return",
                (Way::Bare, _) => "bare",
            });
            match mark.trim() {
                "not a site" => assert_eq!(got, None, "{file}:{line} is no site"),
                want @ ("reported" | "answered" | "answered without an error return" | "bare") => {
                    assert_eq!(got, Some(want), "{file}:{line}");
                    marked += 1;
                }
                _ => continue,
            }
            checked += 1;
        }
        assert_eq!(
            marked,
            by_line.len(),
            "{file}: every site carries its mark ({:?})",
            by_line.keys().collect::<Vec<_>>()
        );
    }
    assert!(checked > 30, "the fixture is read ({checked} marks)");
}

/// The allow list is the third way: a file's bare sites pass when its row counts them
/// exactly, and fail with no row or a wrong count.
#[test]
fn the_allow_list_lets_counted_sites_through() {
    let found: BTreeMap<String, usize> = diagnostics_allow::production_sources(FIXTURE)
        .into_iter()
        .map(|(file, code)| {
            let bare = sites(&code).iter().filter(|s| s.way == Way::Bare).count();
            (file, bare)
        })
        .collect();
    let allowed = format!("{FIXTURE}/allowed.rs");
    let lib = format!("{FIXTURE}/lib.rs");
    assert_eq!(found[&allowed], 2);
    assert!(found[&lib] > 0, "the fixture's lib.rs has bare sites");
    let rows_with = |file: &str, count: usize| -> Vec<AllowRow> {
        let text = format!(
            "[[allow]]\ncheck = \"{CHECK}\"\nfile = \"{file}\"\ncount = {count}\n\
             plan = \"plan DF Task 10\"\nreason = \"a fixture\"\n"
        );
        diagnostics_allow::parse(&text).expect("the fixture's row parses")
    };
    let only_allowed: BTreeMap<String, usize> = found
        .iter()
        .filter(|(f, _)| **f == allowed)
        .map(|(f, n)| (f.clone(), *n))
        .collect();
    // Counted exactly: passes.
    assert_eq!(
        diagnostics_allow::mismatches(&rows_with(&allowed, 2), CHECK, &only_allowed),
        Vec::<String>::new()
    );
    // A row of another check doesn't count.
    let other: Vec<AllowRow> = rows_with(&allowed, 2)
        .into_iter()
        .map(|r| AllowRow {
            check: "event-kind".to_string(),
            ..r
        })
        .collect();
    assert_eq!(
        diagnostics_allow::mismatches(&other, CHECK, &only_allowed).len(),
        1
    );
    // Counted too high: the row must come down.
    let high = diagnostics_allow::mismatches(&rows_with(&allowed, 3), CHECK, &only_allowed);
    assert!(high[0].contains("fewer than the 3"), "{high:?}");
    // A bare warning with no row fails, naming its file.
    let bare = diagnostics_allow::mismatches(&rows_with(&allowed, 2), CHECK, &found);
    assert_eq!(bare.len(), 1, "{bare:?}");
    assert!(bare[0].starts_with(&format!("{lib}: ")), "{bare:?}");
    assert!(bare[0].contains("lets none through"), "{bare:?}");
}

#[test]
fn masking_blanks_comments_strings_and_chars() {
    let text = "a /* b /* c */ d */ e // f\n\"g\\\"h\" r#\"i\"j\"# b'k' '\\'' 'l' x<'m> \
                br\"n\" 'é' \"ü\" o";
    let masked = mask(text);
    assert_eq!(masked.len(), text.len());
    let words: Vec<&str> = masked.split_whitespace().collect();
    assert_eq!(
        words,
        [
            "a", "e", "\"", "\"", "r#\"", "\"#", "b'", "'", "'", "'", "'", "'", "x<'m>", "br\"",
            "\"", "'", "'", "\"", "\"", "o"
        ]
    );
    assert_eq!(masked.lines().count(), 2, "newlines are kept");
}

// ---- the scan ----

/// The sites of `code` (production source, test modules already cut), in order.
fn sites(code: &str) -> Vec<Site> {
    let m = mask(code);
    let b = m.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if !is_ident(b[i]) || (i > 0 && is_ident(b[i - 1])) {
            i += 1;
            continue;
        }
        let start = i;
        let end = ident_end(b, i);
        i = end;
        let name = &m[start..end];
        if !matches!(name, "warn" | "error" | "event") {
            continue;
        }
        let bang = skip_ws(b, end);
        if b.get(bang) != Some(&b'!') {
            continue;
        }
        let open = skip_ws(b, bang + 1);
        if !matches!(b.get(open), Some(b'(' | b'[' | b'{')) {
            continue;
        }
        let close = closing(b, open);
        let args = &m[open..close];
        if name == "event"
            && !has_path(args, &["Level", "WARN"])
            && !has_path(args, &["Level", "ERROR"])
        {
            continue;
        }
        // The block's inside, without its braces.
        let (block_open, block_close) = match enclosing_block(b, start) {
            Some(o) => (o + 1, closing(b, o)),
            None => (0, b.len()),
        };
        let way = if reported(&own_level(&m[block_open..block_close])) {
            Way::Reported
        } else if answered(args) {
            Way::Answered
        } else {
            Way::Bare
        };
        out.push(Site {
            line: m[..start].matches('\n').count() + 1,
            way,
            error_return: error_return(&m[(close + 1).min(block_close)..block_close]),
        });
        i = close;
    }
    out
}

/// `text` with its comments, string literals and character literals blanked (every byte but a
/// newline becomes a space; the quotes stay), so the result has the same length and lines.
fn mask(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = b.to_vec();
    let blank = |out: &mut Vec<u8>, from: usize, to: usize| {
        for c in &mut out[from..to.min(b.len())] {
            if *c != b'\n' {
                *c = b' ';
            }
        }
    };
    let mut i = 0;
    while i < b.len() {
        let after_ident = i > 0 && is_ident(b[i - 1]);
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'/') => {
                let end = text[i..].find('\n').map_or(b.len(), |n| i + n);
                blank(&mut out, i, end);
                i = end;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                let (mut depth, mut j) = (1, i + 2);
                while j < b.len() && depth > 0 {
                    if b[j..].starts_with(b"/*") {
                        depth += 1;
                        j += 2;
                    } else if b[j..].starts_with(b"*/") {
                        depth -= 1;
                        j += 2;
                    } else {
                        j += 1;
                    }
                }
                blank(&mut out, i, j);
                i = j;
            }
            b'r' | b'b' if !after_ident && raw_string_start(b, i).is_some() => {
                let (content, hashes) = raw_string_start(b, i).expect("checked");
                let mut close = vec![b'"'];
                close.extend(std::iter::repeat_n(b'#', hashes));
                let end = b[content..]
                    .windows(close.len())
                    .position(|w| w == close.as_slice())
                    .map_or(b.len(), |n| content + n);
                blank(&mut out, content, end);
                i = end + close.len();
            }
            b'"' => {
                let mut j = i + 1;
                while j < b.len() && b[j] != b'"' {
                    j += if b[j] == b'\\' { 2 } else { 1 };
                }
                blank(&mut out, i + 1, j);
                i = j + 1;
            }
            b'\'' if b.get(i + 1) == Some(&b'\\') => {
                // An escaped character: '\n', '\'', '\u{…}'.
                let end = b[i + 3..]
                    .iter()
                    .position(|c| *c == b'\'')
                    .map_or(b.len(), |n| i + 3 + n);
                blank(&mut out, i + 1, end);
                i = end + 1;
            }
            b'\'' => {
                // A character literal, or else a lifetime or label.
                let width = text[i + 1..].chars().next().map_or(0, char::len_utf8);
                if width > 0 && b.get(i + 1 + width) == Some(&b'\'') {
                    blank(&mut out, i + 1, i + 1 + width);
                    i += 2 + width;
                } else {
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    String::from_utf8(out).expect("whole characters are blanked")
}

/// For a raw string (`r"`, `r#"`, `br"`, …) starting at `i`: where its text starts and how
/// many `#` close it.
fn raw_string_start(b: &[u8], i: usize) -> Option<(usize, usize)> {
    let mut k = i;
    if b[k] == b'b' {
        k += 1;
    }
    if b.get(k) != Some(&b'r') {
        return None;
    }
    k += 1;
    let hashes = b[k..].iter().take_while(|c| **c == b'#').count();
    (b.get(k + hashes) == Some(&b'"')).then_some((k + hashes + 1, hashes))
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

fn ident_end(b: &[u8], i: usize) -> usize {
    i + b[i..].iter().take_while(|c| is_ident(**c)).count()
}

fn skip_ws(b: &[u8], i: usize) -> usize {
    i + b[i..]
        .iter()
        .take_while(|c| c.is_ascii_whitespace())
        .count()
}

/// The index of the bracket that closes the one at `open` (masked text), or the end.
fn closing(b: &[u8], open: usize) -> usize {
    let mut depth = 0usize;
    for (j, c) in b.iter().enumerate().skip(open) {
        match c {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    return j;
                }
            }
            _ => {}
        }
    }
    b.len()
}

/// The `{` of the innermost block around `at` (masked text).
fn enclosing_block(b: &[u8], at: usize) -> Option<usize> {
    let mut depth = 0usize;
    for j in (0..at).rev() {
        match b[j] {
            b'}' => depth += 1,
            b'{' if depth == 0 => return Some(j),
            b'{' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// The names in `text` (masked), with where each starts and ends.
fn idents(text: &str) -> Vec<(usize, usize)> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if is_ident(b[i]) && (i == 0 || !is_ident(b[i - 1])) {
            let end = ident_end(b, i);
            out.push((i, end));
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

/// Whether `text` holds the path `a::b` (spaces allowed around `::`).
fn has_path(text: &str, path: &[&str; 2]) -> bool {
    let b = text.as_bytes();
    idents(text).iter().any(|&(s, e)| {
        if &text[s..e] != path[0] {
            return false;
        }
        let k = skip_ws(b, e);
        if !b[k..].starts_with(b"::") {
            return false;
        }
        let k = skip_ws(b, k + 2);
        let end = ident_end(b, k);
        &text[k..end] == path[1]
    })
}

/// Masked text with every `{ … }` in it blanked, braces included, so only its own level is left.
fn own_level(text: &str) -> String {
    let mut depth = 0usize;
    text.chars()
        .map(|c| match c {
            '{' => {
                depth += 1;
                ' '
            }
            '}' => {
                depth = depth.saturating_sub(1);
                ' '
            }
            c if depth > 0 && c != '\n' => ' ',
            c => c,
        })
        .collect()
}

/// Whether a block's own level (masked, from [`own_level`]) reports to Diagnostics (module docs).
fn reported(block: &str) -> bool {
    let b = block.as_bytes();
    idents(block).iter().any(|&(s, e)| {
        let name = &block[s..e];
        if !matches!(name, "report" | "report_error") || b.get(skip_ws(b, e)) != Some(&b'(') {
            return false;
        }
        let before = block[..s].trim_end();
        if let Some(path) = before.strip_suffix("::") {
            let owner = path.trim_end();
            let owner =
                &owner[owner.len() - owner.bytes().rev().take_while(|c| is_ident(*c)).count()..];
            return name == "report"
                && (matches!(owner, "Diagnostics" | "ErrorSink")
                    || owner.to_ascii_lowercase().contains("diagnostics"));
        }
        let Some(receiver) = before.strip_suffix('.') else {
            return false;
        };
        if name == "report_error" {
            return true;
        }
        let receiver = receiver.trim_end();
        let last = &receiver
            [receiver.len() - receiver.bytes().rev().take_while(|c| is_ident(*c)).count()..];
        let last = last.to_ascii_lowercase();
        last.contains("diagnostics") || last.contains("sink")
    })
}

/// Whether macro arguments (masked) hold the field `answered = true`.
fn answered(args: &str) -> bool {
    let b = args.as_bytes();
    idents(args).iter().any(|&(s, e)| {
        if &args[s..e] != "answered" {
            return false;
        }
        let k = skip_ws(b, e);
        if b.get(k) != Some(&b'=') || b.get(k + 1) == Some(&b'=') {
            return false;
        }
        let k = skip_ws(b, k + 1);
        let end = ident_end(b, k);
        &args[k..end] == "true"
    })
}

/// Whether the text after a site, to its block's end (masked), returns an error at the
/// block's own level (module docs).
fn error_return(after: &str) -> bool {
    // Only the block's own level is read, and inside parentheses or brackets only the outermost
    // pair is kept, so `Err(…)` stays `Err( )` and `tx.send(Err(e))` becomes `tx.send(      )`.
    let mut depth = 0usize;
    let level: String = own_level(after)
        .chars()
        .map(|c| match c {
            '(' | '[' => {
                depth += 1;
                if depth == 1 { c } else { ' ' }
            }
            ')' | ']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 { c } else { ' ' }
            }
            c if depth > 0 && c != '\n' => ' ',
            c => c,
        })
        .collect();
    let b = level.as_bytes();
    if has_path(&level, &["Outcome", "Error"]) {
        return true;
    }
    idents(&level).iter().any(|&(s, e)| match &level[s..e] {
        "ErrorBody" => true,
        "Err" => {
            let open = skip_ws(b, e);
            if b.get(open) != Some(&b'(') {
                return false;
            }
            let mut k = skip_ws(b, closing(b, open) + 1);
            while b.get(k) == Some(&b')') {
                k = skip_ws(b, k + 1);
            }
            let rest = &level[k.min(level.len())..];
            let pattern = rest.starts_with("=>")
                || (rest.starts_with('=') && !rest.starts_with("=="))
                || rest.starts_with('|')
                || (rest.starts_with("if")
                    && !rest[2..].starts_with(|c: char| c == '_' || c.is_ascii_alphanumeric()));
            !pattern
        }
        _ => false,
    })
}
