//! The private ids (item 5 of [`super`]'s docs): what counts as one, and where a tree, a range of
//! commits or a push holds them.

use super::{
    Added, Denylist, Finding, RawEntry, UTF16_READINGS, What, commit_ids, decode_utf16,
    each_object, git, git_command, git_stdin, is_sha, is_text, message_lines, parse_object,
    parse_patches, patches, read_whole, redact, short,
};
use crate::dev::guard::escape_controls;
use anyhow::{Context, Result, bail};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// A byte that continues a word: an ASCII letter or digit, or `_`.
fn word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// The end of the run of ASCII digits that starts at `at`.
fn digits_end(s: &[u8], at: usize) -> usize {
    at + s[at.min(s.len())..]
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count()
}

/// The end of a ledger ruling label at `at`: `T`, a task number and an optional lowercase
/// letter, or `DF`; then hyphen-joined parts of ASCII letters and digits. It is a label when
/// the first part starts with a letter, or when it starts with a digit and a later part starts
/// with a lowercase letter.
fn ruling_label_end(s: &[u8], at: usize) -> Option<usize> {
    let start = if s[at] == b'T' {
        let j = digits_end(s, at + 1);
        if j == at + 1 {
            return None;
        }
        match (s.get(j), s.get(j + 1)) {
            (Some(c), Some(b'-')) if c.is_ascii_lowercase() => j + 1,
            _ => j,
        }
    } else if s[at..].starts_with(b"DF") {
        at + 2
    } else {
        return None;
    };
    // What the first part starts with, and whether a later one starts with a lowercase letter.
    let mut first: Option<u8> = None;
    let mut lowercase_follows = false;
    let mut j = start;
    while s.get(j) == Some(&b'-') && s.get(j + 1).is_some_and(u8::is_ascii_alphanumeric) {
        let from = j + 1;
        if first.is_none() {
            first = Some(s[from]);
        } else {
            lowercase_follows |= s[from].is_ascii_lowercase();
        }
        j = from
            + s[from..]
                .iter()
                .take_while(|b| b.is_ascii_alphanumeric())
                .count();
    }
    (first?.is_ascii_alphabetic() || lowercase_follows).then_some(j)
}

/// The end of a plan 6c ledger label at `at`: the literal `6c`, then one or more hyphen-joined
/// lowercase words, the first of two letters or more. It starts a word, and not after a
/// hyphen, a dot or a slash, so `plan-6c-v2`, a file such as `<date>-plan-6c-<words>.md` and a
/// hex string or UUID holding `6c-` are not one. Only the plan's own name: a digit and a
/// letter in general (`3d-model`, `8b-instruct`) are public words.
fn plan_6c_label_end(s: &[u8], at: usize, prev: Option<u8>) -> Option<usize> {
    if !s[at..].starts_with(b"6c-")
        || prev.is_some_and(|b| word_byte(b) || matches!(b, b'-' | b'.' | b'/'))
    {
        return None;
    }
    let mut j = at + 2;
    let mut words = 0;
    while s.get(j) == Some(&b'-') && s.get(j + 1).is_some_and(u8::is_ascii_lowercase) {
        let from = j + 1;
        let end = from
            + s[from..]
                .iter()
                .take_while(|b| b.is_ascii_lowercase())
                .count();
        if words == 0 && end - from < 2 {
            return None;
        }
        words += 1;
        j = end;
    }
    (words > 0 && !s.get(j).copied().is_some_and(word_byte)).then_some(j)
}

/// The end of `prefix` then one or more digits at `at`, and an optional lowercase letter (a
/// sub-item, `<n>a`), when no word character follows.
fn numbered_end(s: &[u8], at: usize, prefix: &[u8], max_digits: usize) -> Option<usize> {
    if !s[at..].starts_with(prefix) {
        return None;
    }
    let from = at + prefix.len();
    let mut end = digits_end(s, from);
    let n = end - from;
    if !(1..=max_digits).contains(&n) {
        return None;
    }
    if s.get(end).is_some_and(u8::is_ascii_lowercase)
        && !s.get(end + 1).copied().is_some_and(word_byte)
    {
        end += 1;
    }
    (!s.get(end).copied().is_some_and(word_byte)).then_some(end)
}

/// The end of a review finding id at `at`: one of `N`, `K`, `G`, `L` or `M`, a hyphen, a
/// number and an optional lowercase letter; one of `B`, `C`, `D`, `H`, `I`, `Q`, `R` or `S`, a
/// hyphen, one or two digits and an optional lowercase letter; `NF-` and a number; or any
/// capital, a hyphen and two to five capitals and digits that start with a capital and end
/// with a digit (a reviewer's lettered id, `A-RL<n>`). Not after a hyphen, so a plan's ruling
/// (`P3-R<n>`) is never one.
fn finding_id_end(s: &[u8], at: usize, prev: Option<u8>) -> Option<usize> {
    if prev == Some(b'-') {
        return None;
    }
    if let Some(end) = numbered_end(s, at, b"NF-", usize::MAX) {
        return Some(end);
    }
    if s.get(at + 1) != Some(&b'-') {
        return None;
    }
    // A further `-<digit>` (or `-<n>`) makes it a longer code, such as a Windows security id
    // (`S-1-5-21-…`), not a finding id.
    let more = |end: usize| {
        s.get(end) == Some(&b'-')
            && s.get(end + 1)
                .is_some_and(|b| b.is_ascii_digit() || *b == b'<')
    };
    if b"NKGLM".contains(&s[at])
        && let Some(end) = numbered_end(s, at + 2, b"", usize::MAX)
        && !more(end)
    {
        return Some(end);
    }
    if b"BCDHIQRS".contains(&s[at])
        && let Some(end) = numbered_end(s, at + 2, b"", 2)
        && !more(end)
    {
        return Some(end);
    }
    let end = at
        + 2
        + s[at + 2..]
            .iter()
            .take_while(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            .count();
    let run = &s[at + 2..end];
    (run.len() >= 2
        && run.len() <= 5
        && run[0].is_ascii_uppercase()
        && run[run.len() - 1].is_ascii_digit()
        && !s.get(end).copied().is_some_and(word_byte))
    .then_some(end)
}

/// The words that a review's finding ids follow, as [`after_review_word`] reads them; `review`
/// covers `re-review`, since a word may start after a hyphen.
const REVIEW_WORDS: [&str; 11] = [
    "review",
    "reviews",
    "finding",
    "findings",
    "audit",
    "audits",
    "re-check",
    "re-checks",
    "review comment",
    "review comments",
    "review found",
];

/// Whether `before` ends with a review word and what may stand between it and a label: spaces;
/// a comma, colon or semicolon and spaces; or an opening round or square bracket, with or
/// without spaces around it. A full stop ends the sentence and doesn't count. A review word is
/// one of [`REVIEW_WORDS`], alone or with a number after it (`review 2`), `round` and a number
/// (all in any case), `QA<n>` or `T<n>`.
fn after_review_word(before: &[u8]) -> bool {
    let spaced = before.trim_ascii_end();
    let trimmed = match spaced {
        [head @ .., b'(' | b'['] => head.trim_ascii_end(),
        _ if spaced.len() == before.len() => return false,
        [head @ .., b',' | b':' | b';'] => head,
        _ => spaced,
    };
    let ends_with = |text: &[u8], word: &str| {
        text.len().checked_sub(word.len()).is_some_and(|at| {
            text[at..].eq_ignore_ascii_case(word.as_bytes())
                && !at.checked_sub(1).is_some_and(|j| word_byte(text[j]))
        })
    };
    let review = |text: &[u8]| REVIEW_WORDS.iter().any(|word| ends_with(text, word));
    let digits = trimmed
        .iter()
        .rev()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if digits == 0 {
        return review(trimmed);
    }
    let head = &trimmed[..trimmed.len() - digits];
    let name = head.trim_ascii_end();
    if name.len() < head.len() {
        return review(name) || ends_with(name, "round");
    }
    ["QA", "T"]
        .iter()
        .any(|word| head.ends_with(word.as_bytes()) && ends_with(head, word))
}

/// What may stand between two items of a review's list ([`review_item_end`]).
const LIST_JOINS: [&str; 8] = [", ", " and ", ", and ", " or ", " & ", "/", "-", "\u{2013}"];

/// The end of an item of a review's list at `at`: a finding id without its hyphen, or a public
/// ruling (`R<n>`, which [`ids_in`] doesn't report). It stands right after a review word
/// ([`after_review_word`]), or after one of [`LIST_JOINS`] and the item that ends at `last`;
/// anywhere else the same letters are a milestone, a spike or code. An id is two capitals, or
/// one of `A` to `D`, `G` to `I`, `K` to `N`, `S`, `m` or `n`, then one or two digits and an
/// optional lowercase letter. `M<n>` with a letter is a milestone wherever it stands, and an id before a
/// dot and a digit is a spike's step (`S<n>.<n>`).
fn review_item_end(s: &[u8], at: usize, last: Option<usize>) -> Option<usize> {
    let capitals = s[at..]
        .iter()
        .take_while(|b| b.is_ascii_uppercase())
        .count();
    // `m` and `n`, a review's small findings.
    let lowercase = matches!(s[at], b'm' | b'n');
    if !(capitals == 2 || lowercase || capitals == 1 && b"ABCDGHIKLMNRS".contains(&s[at])) {
        return None;
    }
    let end = numbered_end(s, at + capitals + usize::from(lowercase), b"", 2)?;
    let milestone = capitals == 1 && s[at] == b'M' && s[end - 1].is_ascii_lowercase();
    let step = s.get(end) == Some(&b'.') && s.get(end + 1).is_some_and(u8::is_ascii_digit);
    let in_list = last.is_some_and(|from| {
        LIST_JOINS
            .iter()
            .any(|join| s[from..at] == *join.as_bytes())
    });
    (!milestone && !step && (in_list || after_review_word(&s[..at]))).then_some(end)
}

/// The en dash, which joins a range as a hyphen does.
const EN_DASH: &[u8] = "\u{2013}".as_bytes();

/// `N`, `P`, `R` or `U` and exactly three digits at `at` (no more digits after them).
fn probe_row_at(s: &[u8], at: usize) -> bool {
    s.get(at).is_some_and(|b| b"NPRU".contains(b)) && digits_end(s, at + 1) == at + 4
}

/// The end of a probe row id at `at`: `N`, `P`, `R` or `U` and exactly three digits, standing
/// in prose: after a space, `(`, `[`, `,`, `/`, a backtick, or Markdown's `*` or `_` (bold or
/// italics), or at the line's start, or after a range's hyphen or en dash (`R<nnn>-R<nnn>`);
/// before a space, sentence punctuation (`.`, `,`, `;`, `:`, `?`, `!`), a bracket, `/`, a
/// backtick, `*` or `_`, an apostrophe (a possessive), a range's hyphen or en dash, a carriage
/// return, or the line's end. A quoted code value is not one.
fn probe_row_end(s: &[u8], at: usize, prev: Option<u8>) -> Option<usize> {
    let before = |b: u8| {
        matches!(
            b,
            b' ' | b'\t' | b'(' | b'[' | b',' | b'/' | b'`' | b'*' | b'_'
        )
    };
    let after = |b: u8| {
        matches!(
            b,
            b' ' | b'\t'
                | b')'
                | b']'
                | b','
                | b'.'
                | b';'
                | b':'
                | b'?'
                | b'!'
                | b'/'
                | b'`'
                | b'\''
                | b'*'
                | b'_'
                | b'\r'
        )
    };
    if !probe_row_at(s, at) {
        return None;
    }
    // A range's second end: a probe row id, then a hyphen or an en dash, then this one.
    let range_end = [&b"-"[..], EN_DASH].iter().any(|dash| {
        at >= 4 + dash.len() && s[..at].ends_with(dash) && probe_row_at(s, at - dash.len() - 4)
    });
    if !range_end && !prev.is_none_or(before) {
        return None;
    }
    let end = at + 4;
    let rest = &s[end..];
    let range_start = [&b"-"[..], EN_DASH]
        .iter()
        .any(|dash| rest.starts_with(dash) && probe_row_at(s, end + dash.len()));
    let possessive = "\u{2019}".as_bytes();
    (rest.first().copied().is_none_or(after) || range_start || rest.starts_with(possessive))
        .then_some(end)
}

/// A public name that has a private id's shape ([`LOOK_ALIKES`]).
enum LookAlike {
    /// This id exactly.
    Exact(&'static str),
    /// This prefix and one or more digits.
    Numbered(&'static str),
    /// A quarter: `Q` and 1 to 4, a space and a four-digit year, not followed by `-` and a
    /// digit (a question number before a date stays a question number).
    Quarter,
    /// One of these ids (the first list) and, after spaces, one of these whole words (the
    /// second; case ignored). Any other use of the id is a label.
    Before(&'static [&'static str], &'static [&'static str]),
    /// This id right after this text.
    After(&'static str, &'static str),
    /// A model's version: `Q` and a number right after this model name.
    Version(&'static str),
    /// The start of a Windows security id, `S` and 1: before a hyphen that no word follows
    /// (a quoted start), or on a line that spells more of one (`S-1-5`).
    SecurityId,
}

/// The public names that look like private ids, never reported. One list, so each keep is
/// named and explained.
const LOOK_ALIKES: &[LookAlike] = &[
    // EBU R 128, the broadcast loudness standard (audio work).
    LookAlike::Exact("R128"),
    // git's rename score at 100 % (`R100` in `--raw` and `--name-status` output).
    LookAlike::Exact("R100"),
    // E-AC-3, Dolby Digital Plus (an audio codec).
    LookAlike::Exact("E-AC3"),
    // Meta's V-JEPA video models (V-JEPA2 and later).
    LookAlike::Numbered("V-JEPA"),
    // A GPU class, after NVIDIA's T4.
    LookAlike::Exact("T4-class"),
    // An MRI contrast, in image papers.
    LookAlike::Exact("T2-weighted"),
    // Google's T5 text-encoder sizes, as model cards write them.
    LookAlike::Exact("T5-base"),
    LookAlike::Exact("T5-large"),
    LookAlike::Exact("T5-small"),
    LookAlike::Exact("T5-xxl"),
    LookAlike::Exact("T5-XXL"),
    // Media formats.
    LookAlike::Exact("MP3"),
    LookAlike::Exact("MP4"),
    LookAlike::Exact("AV1"),
    LookAlike::Exact("VP9"),
    // Kubernetes.
    LookAlike::Exact("K8s"),
    // A video model, and the other MRI contrast.
    LookAlike::Exact("T2-Turbo"),
    LookAlike::Exact("T1-weighted"),
    // A processor's caches, and the norms and losses of papers on models.
    LookAlike::Before(
        &["L1", "L2", "L-1", "L-2"],
        &[
            "cache", "caches", "distance", "loss", "losses", "norm", "norms",
        ],
    ),
    // Object storage of Amazon and Backblaze.
    LookAlike::Before(&["S3", "B2"], &["bucket", "buckets", "storage"]),
    LookAlike::After("Backblaze ", "B2"),
    // Paper sizes.
    LookAlike::Before(
        &["A4", "A5"],
        &["page", "pages", "paper", "sheet", "sheets"],
    ),
    // Apple's processor and NVIDIA's data-centre card.
    LookAlike::Before(&["M4"], &["chip", "chips"]),
    LookAlike::Before(&["P100"], &["gpu", "gpus"]),
    // The cost of an algorithm.
    LookAlike::After("O(", "N-1"),
    // P-H3-Image, an image model ComfyUI supports.
    LookAlike::Exact("P-H3"),
    // A quarter of a year (`Q3 2026`).
    LookAlike::Quarter,
    // A model quantization (`Q8 GGUF`, `Q4 quant`, `Q5 quantized`).
    LookAlike::Before(
        &["Q2", "Q3", "Q4", "Q5", "Q6", "Q7", "Q8"],
        &[
            "gguf",
            "quant",
            "quants",
            "quantized",
            "quantised",
            "quantization",
            "quantisation",
        ],
    ),
    // Vidu, a video model whose versions are named like quantizations.
    LookAlike::Version("Vidu "),
    // Windows security ids (`S-1-5-18`), in code that reads or tests them.
    LookAlike::SecurityId,
];

/// Whether `id`, found in `line` and ending at byte `end`, is one of [`LOOK_ALIKES`].
fn looks_alike(id: &str, line: &str, end: usize) -> bool {
    LOOK_ALIKES.iter().any(|keep| match keep {
        LookAlike::Exact(name) => id == *name,
        LookAlike::Numbered(prefix) => id
            .strip_prefix(prefix)
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())),
        LookAlike::Quarter => {
            let rest = &line.as_bytes()[end..];
            matches!(id, "Q1" | "Q2" | "Q3" | "Q4")
                && rest.first() == Some(&b' ')
                && rest.len() >= 5
                && rest[1..5].iter().all(u8::is_ascii_digit)
                && !rest.get(5).copied().is_some_and(word_byte)
                && !(rest.get(5) == Some(&b'-') && rest.get(6).is_some_and(u8::is_ascii_digit))
        }
        LookAlike::Before(ids, words) => {
            let next = line[end..]
                .trim_start_matches([' ', '\t'])
                .split(|c: char| !c.is_ascii_alphanumeric())
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            ids.contains(&id) && words.contains(&next.as_str())
        }
        LookAlike::After(text, name) => id == *name && line[..end - id.len()].ends_with(text),
        LookAlike::Version(model) => id.starts_with('Q') && line[..end - id.len()].ends_with(model),
        LookAlike::SecurityId => {
            let more = |rest: &str, next: fn(&u8) -> bool| {
                rest.strip_prefix('-')
                    .and_then(|r| r.as_bytes().first())
                    .is_some_and(next)
            };
            id == "S-1"
                && (more(&line[end..], |b| !b.is_ascii_alphanumeric())
                    || line
                        .match_indices(id)
                        .any(|(at, _)| more(&line[at + id.len()..], u8::is_ascii_digit)))
        }
    })
}

/// The private ids in one line, each once, in order of appearance ([`private_ids`]); with
/// `file_line`, one in double quotes is a code value (a test's malformed id), not a reference,
/// and is kept. A commit or tag message gets no such pass.
pub(super) fn ids_in(line: &str, file_line: bool) -> Vec<String> {
    let s = line.as_bytes();
    let mut out: Vec<String> = Vec::new();
    // The end of the last item of a review's list ([`review_item_end`]).
    let mut last: Option<usize> = None;
    let mut i = 0;
    while i < s.len() {
        let prev = i.checked_sub(1).map(|j| s[j]);
        if s[i] == b'6'
            && let Some(end) = plan_6c_label_end(s, i, prev)
        {
            let quoted = file_line && prev == Some(b'"') && s.get(end) == Some(&b'"');
            let id = line[i..end].to_string();
            if !quoted && !out.contains(&id) {
                out.push(id);
            }
            i = end;
            continue;
        }
        // Only a review's small finding starts with a lowercase letter.
        let lowercase = matches!(s[i], b'm' | b'n');
        if !s[i].is_ascii_uppercase() && !lowercase {
            i += 1;
            continue;
        }
        // After `_`, only a probe row in Markdown italics (`_R<nnn>_`) starts.
        let italic = prev == Some(b'_') && !i.checked_sub(2).is_some_and(|j| word_byte(s[j]));
        if prev.is_some_and(word_byte) && !italic {
            i += 1;
            continue;
        }
        let end = if lowercase {
            None
        } else if italic {
            probe_row_end(s, i, prev)
        } else {
            ruling_label_end(s, i)
                .or_else(|| numbered_end(s, i, b"C-R", usize::MAX))
                .or_else(|| numbered_end(s, i, b"Q", 3))
                .or_else(|| finding_id_end(s, i, prev))
                .or_else(|| probe_row_end(s, i, prev))
        };
        if end.is_none()
            && !italic
            && let Some(item) = review_item_end(s, i, last)
        {
            last = Some(item);
            let id = line[i..item].to_string();
            let ruling = s[i] == b'R' && s[i + 1].is_ascii_digit();
            if !ruling && !looks_alike(&id, line, item) && !out.contains(&id) {
                out.push(id);
            }
            i = item;
            continue;
        }
        match end {
            Some(end) => {
                let quoted = file_line && prev == Some(b'"') && s.get(end) == Some(&b'"');
                let id = line[i..end].to_string();
                if !quoted && !looks_alike(&id, line, end) && !out.contains(&id) {
                    out.push(id);
                }
                i = end;
            }
            None => i += 1,
        }
    }
    out
}

/// The private ids in one line of a file, each once, in order of appearance. They are the ids
/// of the plans' private ledgers and reviews:
///
/// - ledger ruling labels: `T<n>-some-words`, `T<n>-<letter>` and the same after `DF`
///   ([`ruling_label_end`]), and plan 6c's: `6c`, a hyphen and lowercase words
///   ([`plan_6c_label_end`]);
/// - `C-R<n>` rulings;
/// - question numbers: `Q` and one to three digits, as a whole word (`Q4_K_M`, a quantization,
///   is not one);
/// - review finding ids: a capital, a hyphen and a number (`N-<n>`, `B-<n>`; the letters are
///   in [`finding_id_end`]), `NF-<n>`, and lettered ones such as `A-RL<n>`;
/// - the same without a hyphen, only right after a review word (`review N<n>`, `round 2, N<n>`)
///   or further on in a list that starts there ([`review_item_end`]);
/// - probe row ids in prose: `R`, `N`, `P` or `U` and three digits, ranges of them included
///   ([`probe_row_end`]).
///
/// A numbered id may end in a sub-item's letter (`<n>a`). Every id starts a word (no letter,
/// digit or `_` before it). One in double quotes is a code value, not a reference, so it is
/// kept; so is every public name on [`LOOK_ALIKES`]. Public ids are never matched: the plan
/// docs' rulings (`PDF-R<n>`, `P4c-R<n>`, any `<plan>-R<n>`), requirement ids (`QA-`, `ARCH-`,
/// `CORE-`, `APP-`, `AI-` and the rest: two or more letters before the hyphen) and the
/// roadmap's `N<n>` numbers (no hyphen, fewer than three digits).
pub(super) fn private_ids(line: &str) -> Vec<String> {
    ids_in(line, true)
}

/// The private ids of a commit or tag message, as `(line, id)`: each line's own (no quote
/// pass), and an id split at its hyphen across a line break (`T<n>-` at a line's end, its
/// words at the next line's start), at its first line.
fn message_ids(message: &str) -> Vec<(usize, String)> {
    let lines: Vec<(usize, &str)> = message_lines(message).collect();
    let mut out: Vec<(usize, String)> = Vec::new();
    for (k, (n, line)) in lines.iter().enumerate() {
        for id in ids_in(line, false) {
            out.push((*n, id));
        }
        let tail = line.trim_end();
        let Some(next) = lines.get(k + 1).map(|(_, l)| l.trim_start()) else {
            continue;
        };
        if !tail.ends_with('-') || next.is_empty() {
            continue;
        }
        let last = tail.rsplit([' ', '\t']).next().unwrap_or(tail);
        let first = next.split([' ', '\t']).next().unwrap_or(next);
        let joined = format!("{last}{first}");
        let parts: Vec<String> = [ids_in(last, false), ids_in(first, false)].concat();
        for id in ids_in(&joined, false) {
            if !parts.contains(&id) {
                out.push((*n, id));
            }
        }
    }
    out
}

/// Findings for the private ids in a commit's or tag's message (`place`: `commit <id>` or
/// `tag <id>`).
pub(super) fn message_id_findings(message: &str, place: &str, out: &mut Vec<Finding>) {
    for (n, id) in message_ids(message) {
        out.push(Finding {
            place: format!("{place} message line {n}"),
            what: What::PrivateId(id),
        });
    }
}

/// One added line that holds a private id: where it is, its text, and the ids. A line of a
/// whole blob (read whole, [`read_whole`]) has `whole`: the reading's label (`" (UTF-16LE)"`,
/// or empty for the UTF-8 reading), and its decoded text.
struct IdLine {
    commit: String,
    path: String,
    line_no: usize,
    text: String,
    whole: Option<String>,
    ids: Vec<String>,
}

/// A line as it is compared between a commit and another (a merge's other parent, the commits a
/// rewrite replaces): without a carriage return at its end, which a patch line keeps and
/// `str::lines` drops.
fn compared(line: &str) -> &str {
    line.strip_suffix('\r').unwrap_or(line)
}

/// The readings of a whole blob ([`read_whole`]): as UTF-8 (label `""`) and in the four UTF-16
/// readings ([`UTF16_READINGS`]).
fn readings(bytes: &[u8]) -> Vec<(String, String)> {
    let mut out = vec![(String::new(), String::from_utf8_lossy(bytes).into_owned())];
    for (reading, le, start) in UTF16_READINGS {
        out.push((
            format!(" ({reading})"),
            decode_utf16(&bytes[start.min(bytes.len())..], le),
        ));
    }
    out
}

/// The lines of a blob as they are compared ([`compared`]): of every reading for a whole blob,
/// else of its text.
fn blob_lines(bytes: &[u8]) -> HashSet<String> {
    let texts = if read_whole(bytes) {
        readings(bytes).into_iter().map(|(_, t)| t).collect()
    } else {
        vec![String::from_utf8_lossy(bytes).into_owned()]
    };
    texts
        .iter()
        .flat_map(|t| t.split('\n').map(|l| compared(l).to_string()))
        .collect()
}

/// One private id in a text file ([`text_ids`]).
pub(super) struct TextId {
    pub(super) line_no: usize,
    /// The reading of a whole blob that shows it ([`readings`]); empty for UTF-8.
    pub(super) reading: String,
    /// The whole line.
    line: String,
    pub(super) id: String,
}

/// The private ids on every line of a blob that is text ([`is_text`]); any other gives none, since
/// its random bytes spell ids by chance. A whole blob is read in each of its readings, and an id
/// that one of them shows isn't reported again from the next (they overlap).
pub(super) fn text_ids(bytes: &[u8]) -> Vec<TextId> {
    let mut out: Vec<TextId> = Vec::new();
    if !is_text(bytes) {
        return out;
    }
    let texts = if read_whole(bytes) {
        readings(bytes)
    } else {
        vec![(String::new(), String::from_utf8_lossy(bytes).into_owned())]
    };
    for (reading, text) in texts {
        let earlier: HashSet<String> = out.iter().map(|t| t.id.clone()).collect();
        for (n, line) in text.split('\n').enumerate() {
            for id in private_ids(line) {
                if !earlier.contains(&id) {
                    out.push(TextId {
                        line_no: n + 1,
                        reading: reading.clone(),
                        line: line.to_string(),
                        id,
                    });
                }
            }
        }
    }
    out
}

/// The private ids on added lines ([`patches`]' or a net diff's `added`), and in every whole
/// blob of `entries` that is text ([`text_ids`]: one with a UTF-16 byte-order mark), each id once;
/// a whole blob's patch lines add nothing more, so a file that isn't text gives none.
fn id_lines(repo: &Path, entries: &[RawEntry], added: &[Added]) -> Result<Vec<IdLine>> {
    let mut blobs: Vec<String> = entries.iter().filter_map(|e| e.blob.clone()).collect();
    blobs.sort();
    blobs.dedup();
    let mut whole: HashMap<String, Vec<TextId>> = HashMap::new();
    each_object(repo, &blobs, |sha, bytes| {
        if !read_whole(bytes) {
            return;
        }
        let mut hits = text_ids(bytes);
        let mut seen = HashSet::new();
        hits.retain(|t| seen.insert(t.id.clone()));
        whole.insert(sha.to_string(), hits);
    })?;
    let mut out = Vec::new();
    for e in entries {
        if let Some(hits) = e.blob.as_ref().and_then(|b| whole.get(b)) {
            for t in hits {
                out.push(IdLine {
                    commit: e.commit.clone(),
                    path: e.path.clone(),
                    line_no: t.line_no,
                    text: t.line.clone(),
                    whole: Some(t.reading.clone()),
                    ids: vec![t.id.clone()],
                });
            }
        }
    }
    for a in added {
        if a.blob.as_ref().is_some_and(|b| whole.contains_key(b)) {
            continue;
        }
        let ids = private_ids(&a.text);
        if !ids.is_empty() {
            out.push(IdLine {
                commit: a.commit.clone(),
                path: a.path.clone(),
                line_no: a.line_no,
                text: a.text.clone(),
                whole: None,
                ids,
            });
        }
    }
    Ok(out)
}

/// The private ids in one file name (a name is published as much as a line), each as a finding
/// placed like the other rules' file-name findings.
pub(super) fn path_id_findings(path: &str, suffix: &str, deny: &Denylist, out: &mut Vec<Finding>) {
    for id in ids_in(path, false) {
        out.push(Finding {
            place: format!("{} (file name{suffix})", redact(path, deny)),
            what: What::PrivateId(id),
        });
    }
}

/// The private ids in the names of the files `entries` add or rename.
fn name_id_findings(
    entries: &[RawEntry],
    suffix: &dyn Fn(&str) -> String,
    deny: &Denylist,
) -> Vec<Finding> {
    let mut out = Vec::new();
    for e in entries.iter().filter(|e| e.named) {
        path_id_findings(&e.path, &suffix(&e.commit), deny, &mut out);
    }
    out
}

/// The texts of commits `ids` that are read as messages, by id: the message, then each
/// `mergetag` header's lines (the tag a merge embeds), as `(place suffix, text)`.
fn commit_texts(repo: &Path, ids: &[String]) -> Result<HashMap<String, Vec<(String, String)>>> {
    let mut out: HashMap<String, Vec<(String, String)>> = HashMap::new();
    each_object(repo, ids, |sha, bytes| {
        let (headers, message) = parse_object(&String::from_utf8_lossy(bytes));
        let mut texts = vec![(String::new(), message)];
        for h in headers.iter().filter(|h| h.key == "mergetag") {
            texts.push((" mergetag".to_string(), h.value.clone()));
        }
        out.insert(sha.to_string(), texts);
    })?;
    Ok(out)
}

/// Findings for the private ids in the messages (and `mergetag` headers) of commits `ids`.
fn commit_id_findings(repo: &Path, ids: &[String], out: &mut Vec<Finding>) -> Result<()> {
    let texts = commit_texts(repo, ids)?;
    for sha in ids {
        for (what, text) in &texts[sha] {
            message_id_findings(text, &format!("commit {}{what}", short(sha)), out);
        }
    }
    Ok(())
}

/// `--range <base>..<head>`'s private ids ([`private_ids`]): in every commit message of the
/// range, and on the lines and file names its net diff adds (`git diff <base>...<head>`, from
/// their merge base; with none, from the empty tree), so an id the range added and removed
/// again is not one.
pub(super) fn range_id_findings(
    repo: &Path,
    base: &str,
    head: &str,
    deny: &Denylist,
) -> Result<Vec<Finding>> {
    let mut out = Vec::new();
    let ids = commit_ids(repo, &[head.to_string(), format!("^{base}")])?;
    commit_id_findings(repo, &ids, &mut out)?;
    let from = match merge_base(repo, base, head)? {
        Some(sha) => sha,
        None => empty_tree(repo)?,
    };
    let diff = git(
        repo,
        &[
            "diff",
            "--raw",
            "-p",
            "--no-color",
            "--no-abbrev",
            "--full-index",
            "--no-ext-diff",
            "--no-textconv",
            "--no-relative",
            "--text",
            "-U0",
            "--inter-hunk-context=0",
            "-M",
            "-l0",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            &from,
            head,
            "--",
        ],
    )?;
    let patch = format!("\u{1}{head}\n{}", String::from_utf8_lossy(&diff));
    let (entries, added) = parse_patches(&patch)?;
    out.extend(name_id_findings(&entries, &|_| String::new(), deny));
    for l in id_lines(repo, &entries, &added)? {
        for id in l.ids {
            out.push(Finding {
                place: format!(
                    "{}:{}{}",
                    redact(&l.path, deny),
                    l.line_no,
                    l.whole.as_deref().unwrap_or("")
                ),
                what: What::PrivateId(id),
            });
        }
    }
    Ok(out)
}

/// The best merge base of `a` and `b`, or `None` when they share no history.
fn merge_base(repo: &Path, a: &str, b: &str) -> Result<Option<String>> {
    let out = git_command(repo, &["merge-base", a, b])
        .output()
        .context("could not run git")?;
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
    match out.status.code() {
        Some(0) if is_sha(&sha) => Ok(Some(sha)),
        Some(1) if sha.is_empty() => Ok(None),
        _ => bail!(
            "git merge-base failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ),
    }
}

/// The empty tree's id in this repository's hash.
fn empty_tree(repo: &Path) -> Result<String> {
    let out = git_stdin(
        repo,
        &["hash-object", "-t", "tree", "--stdin"],
        String::new(),
    )?;
    let tree = String::from_utf8_lossy(&out).trim().to_string();
    if !is_sha(&tree) {
        bail!(
            "git hash-object: unexpected output `{}`",
            escape_controls(&tree)
        );
    }
    Ok(tree)
}

/// Whether `a` is an ancestor of `b` (or the same commit).
pub(super) fn is_ancestor(repo: &Path, a: &str, b: &str) -> Result<bool> {
    let out = git_command(repo, &["merge-base", "--is-ancestor", a, b])
        .output()
        .context("could not run git")?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => bail!(
            "git merge-base --is-ancestor failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ),
    }
}

/// The commit `refs/remotes/origin/main` names, if this clone has it.
pub(super) fn origin_main(repo: &Path) -> Result<Option<String>> {
    let out = git_command(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "refs/remotes/origin/main^{commit}",
        ],
    )
    .output()
    .context("could not run git")?;
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
    match out.status.code() {
        Some(0) if is_sha(&sha) => Ok(Some(sha)),
        Some(1) if sha.is_empty() => Ok(None),
        _ => bail!(
            "git rev-parse failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ),
    }
}

/// The parents of `sha`.
fn parents(repo: &Path, sha: &str) -> Result<Vec<String>> {
    let out = git(repo, &["rev-list", "--parents", "-n", "1", sha, "--"])?;
    let text = String::from_utf8_lossy(&out);
    let mut ids = text.split_whitespace().map(str::to_string);
    ids.next();
    Ok(ids.collect())
}

/// The lines of the file at `path` in commit `rev` ([`blob_lines`]); none when it has no
/// such file.
fn lines_at(repo: &Path, rev: &str, path: &str) -> Result<HashSet<String>> {
    let listing = git(repo, &["ls-tree", "-z", rev, "--", path])?;
    let listing = String::from_utf8_lossy(&listing);
    let mut out = HashSet::new();
    for entry in listing.split('\0').filter(|e| !e.is_empty()) {
        let fields: Vec<&str> = entry.split_whitespace().collect();
        if let [_, "blob", sha, ..] = fields[..] {
            each_object(repo, &[sha.to_string()], |_, bytes| {
                out.extend(blob_lines(bytes));
            })?;
        }
    }
    Ok(out)
}

/// The private ids a push publishes (`scan_push`): in the message (and `mergetag` headers)
/// of every commit `head` reaches and none of `public` reaches, in the names of the files each
/// such commit adds or renames, and on each such commit's own added lines (its patch against
/// its first parent, read as the other rules read it, [`patches`]), so an id one pushed commit
/// adds and a later one removes is still found. Two kinds of line hit are left out, a whole
/// blob's decoded lines included:
/// - in a merge, a line another parent already holds at that path: the first-parent patch
///   shows what the merged side brought, which that side's own commits answer for; the merge's
///   own lines, a conflict resolution, stay;
/// - with `replaced` (the revisions of the commits a rewriting push replaces: the remote's old
///   tip, not `head`, not `origin/main`), a line the replaced commits already added at that
///   path: it is public already. Messages and names get no such pass.
pub(super) fn push_id_findings(
    repo: &Path,
    head: &str,
    public: &[String],
    replaced: Option<&[String]>,
    deny: &Denylist,
) -> Result<Vec<Finding>> {
    let mut out = Vec::new();
    let mut revs = vec![head.to_string()];
    revs.extend(public.iter().map(|sha| format!("^{sha}")));
    let ids = commit_ids(repo, &revs)?;
    commit_id_findings(repo, &ids, &mut out)?;
    let (entries, added) = patches(repo, &revs)?;
    out.extend(name_id_findings(
        &entries,
        &|c| format!(", commit {}", short(c)),
        deny,
    ));
    let hits = id_lines(repo, &entries, &added)?;
    if hits.is_empty() {
        return Ok(out);
    }
    // What the replaced commits added, by path: their added lines, and every line of the
    // whole blobs they wrote.
    let mut old: HashSet<(String, String)> = HashSet::new();
    if let Some(gone) = replaced {
        let (was_entries, was) = patches(repo, gone)?;
        old.extend(
            was.into_iter()
                .map(|a| (a.path, compared(&a.text).to_string())),
        );
        let blobs: Vec<String> = was_entries.iter().filter_map(|e| e.blob.clone()).collect();
        let mut whole_lines: HashMap<String, HashSet<String>> = HashMap::new();
        each_object(repo, &blobs, |sha, bytes| {
            if read_whole(bytes) {
                whole_lines.insert(sha.to_string(), blob_lines(bytes));
            }
        })?;
        for e in &was_entries {
            if let Some(lines) = e.blob.as_ref().and_then(|b| whole_lines.get(b)) {
                old.extend(lines.iter().map(|l| (e.path.clone(), l.clone())));
            }
        }
    }
    let mut other_parents: HashMap<String, Vec<String>> = HashMap::new();
    let mut held: HashMap<(String, String), HashSet<String>> = HashMap::new();
    for l in hits {
        let text = compared(&l.text).to_string();
        if old.contains(&(l.path.clone(), text.clone())) {
            continue;
        }
        if !other_parents.contains_key(&l.commit) {
            let ps = parents(repo, &l.commit)?;
            other_parents.insert(l.commit.clone(), ps.into_iter().skip(1).collect());
        }
        let mut in_parent = false;
        for p in &other_parents[&l.commit] {
            let key = (p.clone(), l.path.clone());
            if !held.contains_key(&key) {
                held.insert(key.clone(), lines_at(repo, p, &l.path)?);
            }
            in_parent |= held[&key].contains(&text);
        }
        if in_parent {
            continue;
        }
        for id in l.ids {
            out.push(Finding {
                place: format!(
                    "{}:{}{} (commit {})",
                    redact(&l.path, deny),
                    l.line_no,
                    l.whole.as_deref().unwrap_or(""),
                    short(&l.commit)
                ),
                what: What::PrivateId(id),
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Repo, deny, none, range, range_to, rendered, utf16le};
    use super::super::{Mode, PushScan, scan, scan_push};
    use super::*;
    use crate::dev::spec_tests::workspace_root;
    use std::io::Write;
    use std::process::Stdio;

    // ---- private ids -------------------------------------------------------------------------
    // Every flagged id is assembled at run time ([`cat`]), so this file's own lines carry none.

    fn cat(parts: &[&str]) -> String {
        parts.concat()
    }

    // Every id below is invented: tests, comments and docs never name a real one. The public
    // names on the keep-list are public, so they are written as they are; a few that an older check
    // refuses are in pieces.

    #[test] // plan DF: private ids
    fn a_ledger_ruling_label_is_flagged_and_a_model_name_is_kept() {
        for label in [
            cat(&["T9", "7-made-up-rule"]),
            cat(&["T9", "6b-sample-check"]),
            cat(&["D", "F-sample-label"]),
            // One letter, or a digit-led part, then a lowercase word.
            cat(&["T9", "5-q-sample-words"]),
            cat(&["D", "F-7x-sample-word"]),
            // A capital part with a further part after it.
            cat(&["T9", "4-WORDS-2"]),
            cat(&["T9", "3-U321-sample"]),
            // A T5 name that isn't a public size.
            cat(&["T", "5-made-up"]),
            // One capital and digits.
            cat(&["T9", "2-F3"]),
            cat(&["T9", "1-R5"]),
            // A lowercase part with capitals inside.
            cat(&["T9", "0-noSuchRule"]),
            // Two capitals and digits.
            cat(&["T9", "-AB1"]),
            // Plan 6c's labels.
            cat(&["6", "c-sample-label"]),
            cat(&["6", "c-made-up"]),
        ] {
            assert_eq!(private_ids(&format!("ruling ({label}): a case")), [label]);
        }
        // A label followed by `_` still ends at the `_`.
        let label = cat(&["T9", "7-made-up"]);
        assert_eq!(private_ids(&format!("({label}_x)")), [label]);
        for kept in [
            "the T5-XXL text encoder",
            "plan 4b's parked T12 review",
            "PDF-R18 and P4c-R12",
            "a T2I-Adapter",
            "a PDF-file",
            // The plan's names, other digit-letter words, and hex holding `6c-`.
            "plan-6c and plan-6c-v2",
            "docs/superpowers/plans/2026-12-19-plan-6c-backups.md",
            "a 3d-model and an 8b-instruct model",
            "id 0f6c-4a2b and 1a2b3c4d-5e6c-7f80-9a0b-1c2d3e4f5a6b",
            "6c-x alone",
            "T9-7 alone",
            // On the keep-list.
            "a T4-class GPU",
            "a T2-weighted scan",
            "T5-base, T5-large, T5-small and T5-xxl",
        ] {
            assert!(private_ids(kept).is_empty(), "{kept}");
        }
    }

    #[test] // plan RF: private ids
    fn a_ruling_label_may_be_one_letter_or_start_with_a_capital() {
        for label in [
            cat(&["T9", "7-q"]),
            cat(&["T9", "6b-q"]),
            cat(&["D", "F-q"]),
            cat(&["T9", "5-q-7"]),
            cat(&["T9", "4-Sample"]),
            cat(&["T9", "3-SAMPLE"]),
            cat(&["T9", "2-S"]),
            cat(&["D", "F-Sample"]),
            // Only the encoder's own name is kept, not another word after `T5-`.
            cat(&["T", "5-Sample"]),
        ] {
            assert_eq!(private_ids(&format!("ruling {label}: a case")), [label]);
        }
        for kept in [
            "Chroma uses T5-XXL only",
            "CLIP-L + T5-XXL",
            "PDF-R1",
            "T9-7",
        ] {
            assert!(private_ids(kept).is_empty(), "{kept}");
        }
    }

    #[test] // plan RF: private ids
    fn a_label_without_a_hyphen_is_flagged_only_right_after_a_review_word() {
        let id = cat(&["N", "9"]);
        for word in [
            "review",
            "re-review",
            "finding",
            "audit",
            "re-check",
            "final Review",
            "RE-REVIEW",
            "review 2",
            "re-review 12",
            "finding 3",
            "audit 2",
            "Re-check 2",
            "fix round 2",
            "QA4",
            "T12",
            // Plurals, and the two words a review's text puts between.
            "reviews",
            "Re-reviews",
            "findings",
            "Findings",
            "audits",
            "re-checks",
            "review comment",
            "Review comments",
            "the review found",
        ] {
            assert_eq!(
                private_ids(&format!("({word} {id}): a case")),
                std::slice::from_ref(&id),
                "{word}"
            );
        }
        for id in [
            cat(&["A", "7"]),
            cat(&["D", "17"]),
            cat(&["G", "7"]),
            cat(&["I", "17"]),
            cat(&["K", "7"]),
            cat(&["M", "17"]),
            cat(&["S", "7"]),
            cat(&["N", "F7"]),
            cat(&["R", "L7"]),
            cat(&["N", "7c"]),
        ] {
            assert_eq!(private_ids(&format!("the review {id}.")), [id]);
        }
        for before in [
            // No review word, or not a whole one, or nothing between it and the label.
            "",
            "see ",
            "spike ",
            "milestone ",
            "preview ",
            "reviewer ",
            "a check ",
            "round ",
            "around 2 ",
            "XT12 ",
            "T ",
            "review",
            "review2 ",
            // Only a label right after the word.
            "review of ",
            "a comment ",
            "we found ",
            "preview found ",
        ] {
            let line = format!("{before}{id} is done");
            assert!(private_ids(&line).is_empty(), "{line}");
        }
        for kept in [
            // Milestones, whatever stands before them.
            "M1a and M1b",
            "the review M1a asks for",
            // Public rulings and pull requests' numbers.
            "ruling T8 R1 and audit R25",
            "review R2",
            // More than two digits, or a longer word.
            "review M365",
            "review M1_x",
            "review M17ab",
            "review ABC1",
            "review E5 and T5 J2",
        ] {
            assert!(private_ids(kept).is_empty(), "{kept}");
        }
    }

    #[test] // plan RF: private ids
    fn a_comma_a_colon_or_a_bracket_may_stand_between_a_review_word_and_its_label() {
        let id = cat(&["N", "9"]);
        for word in [
            "review",
            "Task 7's re-review 2",
            "fix round 3",
            "QA4",
            "T12",
        ] {
            for between in [
                " ", "  ", ", ", ": ", "; ", ",  ", " (", "(", " ( ", " [", "[", "[ ",
            ] {
                let line = format!("{word}{between}{id} is done");
                assert_eq!(private_ids(&line), std::slice::from_ref(&id), "{line}");
            }
            for between in [
                "", ". ", ".", ",", ":", " - ", " of ", ", then ", " (see ", ") ", ".) (",
            ] {
                let line = format!("{word}{between}{id} is done");
                assert!(private_ids(&line).is_empty(), "{line}");
            }
        }
        for kept in [
            "round 2: M1a",
            "round 2, M1b (review)",
            "T5 J2",
            "T5: J2",
            "review (R2)",
            "round 3: S1.3 refuses",
            "check (S)",
        ] {
            assert!(private_ids(kept).is_empty(), "{kept}");
        }
    }

    #[test] // plan RF: private ids
    fn a_list_after_a_review_word_is_read_to_its_end() {
        let (a, b, c) = (cat(&["M", "9"]), cat(&["N", "8"]), cat(&["L", "7c"]));
        for between in [", ", " and ", ", and ", " or ", " & ", "/", "-", "\u{2013}"] {
            let line = format!("(fix round 2, {a}{between}{b}{between}{c})");
            assert_eq!(
                private_ids(&line),
                [a.as_str(), b.as_str(), c.as_str()],
                "{line}"
            );
            // A public ruling isn't reported, and the list goes on after it.
            for line in [
                format!("review {a}{between}R4{between}{b}"),
                format!("review R4{between}{a}{between}{b}"),
            ] {
                assert_eq!(private_ids(&line), [a.as_str(), b.as_str()], "{line}");
            }
        }
        // The list ends at the first thing that is neither.
        for between in [
            " ",
            ". ",
            "; ",
            " to the ",
            ", then ",
            " and the ",
            ", M1a, ",
            " and J2, ",
            ") and ",
        ] {
            let line = format!("review {a}{between}{b}");
            assert_eq!(private_ids(&line), std::slice::from_ref(&a), "{line}");
        }
        // No review word, no list.
        assert!(private_ids(&format!("R4, {a} and {b}")).is_empty());
    }

    #[test] // plan RF: private ids
    fn a_review_s_lowercase_label_is_flagged_only_right_after_a_review_word() {
        let (m, n) = (cat(&["m", "9"]), cat(&["n", "8"]));
        for line in [
            format!("(fix round 2, {m}/{n})"),
            format!("Review 3 ({m}, {n}): a case"),
        ] {
            assert_eq!(private_ids(&line), [m.as_str(), n.as_str()], "{line}");
        }
        for kept in [
            "let m9 = n8 + 1;",
            r#"core.emit("preview:j1", "event")"#,
            "review j1 and t2",
            "the review m365 and m4x4",
        ] {
            assert!(private_ids(kept).is_empty(), "{kept}");
        }
    }

    #[test] // plan RF: private ids
    fn a_security_id_and_a_model_version_are_kept() {
        for kept in [
            concat!(r#"assert!(sid.starts_with("S"#, r#"-1-"), "{sid}");"#),
            concat!(r#"("XS-1-5-18 and S"#, r#"-1 and S-1-5", "S-1-5-21"),"#),
            concat!("| Shengshu | Vidu Q", "4 | up to 4K |"),
        ] {
            assert!(private_ids(kept).is_empty(), "{kept}");
        }
        // The same letters as a finding or a question number stay refused.
        let (s, q) = (cat(&["S", "-1"]), cat(&["Q", "4"]));
        for (line, id) in [
            (format!("// {s}: a broken button"), &s),
            (format!("{s}-sample"), &s),
            (format!("ruling {q}"), &q),
            (format!("Viduo {q}"), &q),
        ] {
            assert_eq!(private_ids(&line), std::slice::from_ref(id), "{line}");
        }
    }

    #[test] // plan RF: private ids
    fn a_technical_name_is_kept_in_the_wording_that_makes_it_one() {
        for kept in [
            "Review MP4 exports, review MP3 files",
            "review: AV1, VP9",
            "finding K8s",
            concat!("T2-Turbo and T1", "-weighted scans"),
            // Names that could be labels, with the word that says what they are.
            "Review L2 cache, audit L1 loss",
            concat!("the L", "-1 loss and the L", "-2 norm"),
            "audit S3 bucket",
            "Audit B2 storage, review Backblaze B2",
            "review A4 paper and review A5 sheets",
            "Review M4 chips",
            concat!("a P", "100 GPU"),
            concat!("it takes O(N", "-1) steps"),
        ] {
            assert!(
                private_ids(kept).is_empty(),
                "{kept}: {:?}",
                private_ids(kept)
            );
        }
        // Without it they are what they look like, and so is another number with it.
        for id in ["M4", "A5", "L2", "S3", "B2"].map(|id| cat(&[&id[..1], &id[1..]])) {
            for line in [
                format!("review {id}"),
                format!("review {id}: storage is full"),
            ] {
                assert_eq!(private_ids(&line), std::slice::from_ref(&id), "{line}");
            }
        }
        for (line, id) in [
            (cat(&["the ", "N", "-1 rows"]), cat(&["N", "-1"])),
            (cat(&["(", "L", "-2)"]), cat(&["L", "-2"])),
            (cat(&["the ", "L", "-3 loss"]), cat(&["L", "-3"])),
            (cat(&["row ", "P", "100."]), cat(&["P", "100"])),
            (cat(&["review ", "M", "5 chips"]), cat(&["M", "5"])),
        ] {
            assert_eq!(private_ids(&line), [id], "{line}");
        }
    }

    #[test] // plan DF: private ids
    fn a_c_r_ruling_is_flagged_and_a_plan_ruling_is_kept() {
        for id in [cat(&["C-", "R907"]), cat(&["C-", "R907a"])] {
            assert_eq!(private_ids(&format!("as {id} says")), [id]);
        }
        for kept in ["as P4c-R12 says", "SPEC-R3", "C-Rx", "ARCH-083", "C-R7ab"] {
            assert!(private_ids(kept).is_empty(), "{kept}");
        }
    }

    #[test] // plan DF: private ids
    fn a_question_number_is_flagged_and_a_quantization_or_quarter_is_kept() {
        let id = cat(&["Q", "91"]);
        assert_eq!(
            private_ids(&format!("(ruling {id})")),
            std::slice::from_ref(&id)
        );
        assert_eq!(
            private_ids(&format!("{id}: the answer")),
            std::slice::from_ref(&id)
        );
        // Not a quarter or a quantization: refused.
        for line in [
            format!("ruling {id} 2026-12-21"),
            format!("{id} 2026 said so"),
            format!("{id} quantity is wrong"),
            format!("{id} GGUF"),
            cat(&["Q", "3 2026-12-21"]),
            cat(&["Q", "9 quant"]),
        ] {
            assert!(!private_ids(&line).is_empty(), "{line}");
        }
        for kept in [
            "GGUF Q4_K_M weights",
            "UD-Q4_K_XL",
            "Qwen3 and QA-086",
            "Q1234 is too long",
            // On the keep-list: a quarter, or a quantization.
            "Q3 2026",
            "by Q4 2027.",
            "Q8 GGUF",
            "Q4 quant",
            "Q6 quants",
            "a Q5 quantized model",
            "Q2 quantisation",
        ] {
            assert!(private_ids(kept).is_empty(), "{kept}");
        }
    }

    #[test] // plan DF: private ids
    fn a_review_finding_id_is_flagged_and_a_requirement_id_is_kept() {
        for id in [
            cat(&["N", "-95"]),
            cat(&["K", "-97"]),
            cat(&["G", "-94"]),
            cat(&["L", "-93"]),
            cat(&["M", "-96"]),
            cat(&["M", "-96a"]),
            // The other letters, with one or two digits.
            cat(&["B", "-7"]),
            cat(&["C", "-9"]),
            cat(&["D", "-8a"]),
            cat(&["H", "-6"]),
            cat(&["I", "-9"]),
            cat(&["Q", "-7"]),
            cat(&["R", "-8"]),
            cat(&["S", "-9"]),
            cat(&["NF", "-9"]),
            cat(&["A-", "RL9"]),
            cat(&["R-", "M9"]),
            cat(&["A-", "R9L9"]),
        ] {
            assert_eq!(private_ids(&format!("review fix {id}: done")), [id]);
        }
        let two = private_ids(&cat(&["Final review A ", "M", "-97 and ", "N-", "I9"]));
        assert_eq!(two, [cat(&["M", "-97"]), cat(&["N-", "I9"])]);
        // A numbered finding id stays refused, whatever word follows it.
        let n = cat(&["N", "-98"]);
        assert_eq!(private_ids(&format!("{n} rows")), [n]);
        for kept in [
            "QA-086, ARCH-121, CORE-047, APP-146, AI-213, IMG-004, KI-2",
            "GT-13 in the backlog",
            "rulings P3-R31 and P4a-R41",
            "Fixes: F-abc123",
            "UTF-16 and x-M1",
            r#"for bad in ["KI-0", "K-99"] {"#,
            "H-1B and B-H and X-RAYS1A",
            "M-6ab",
            "B-123 has three digits",
            "a SID S-1-5-21-1-2-3-1001",
            "a SID (`S-1-<n>-<n>`)",
            // On the keep-list.
            "an E-AC3 track",
            "V-JEPA2 features",
            "the P-H3-Image model",
        ] {
            assert!(private_ids(kept).is_empty(), "{kept}");
        }
    }

    #[test] // plan DF: private ids
    fn a_probe_row_id_in_prose_is_flagged_and_a_code_value_is_kept() {
        let (r, n) = (cat(&["R", "097"]), cat(&["N", "098"]));
        assert_eq!(
            private_ids(&format!("probe rows {r}/{n}.")),
            [r.as_str(), &n]
        );
        let (p, u) = (cat(&["P", "097"]), cat(&["U", "098"]));
        assert_eq!(private_ids(&format!("({p}, {u})")), [p.as_str(), &u]);
        let to = cat(&["R", "099"]);
        // Ranges, with a hyphen or an en dash; backticks; a possessive; Markdown emphasis;
        // `?`, `!` and a carriage return after it.
        assert_eq!(private_ids(&format!("rows {r}-{to}")), [r.as_str(), &to]);
        assert_eq!(
            private_ids(&format!("rows {r}\u{2013}{to}")),
            [r.as_str(), &to]
        );
        for line in [
            format!("row `{r}`"),
            format!("{r}'s case"),
            format!("{r}\u{2019}s case"),
            format!("row **{r}**"),
            format!("row *{r}*"),
            format!("row _{r}_"),
            format!("which, {r}?"),
            format!("see {r}!"),
            format!("row {r}\r"),
        ] {
            assert_eq!(private_ids(&line), [r.as_str()], "{line}");
        }
        for kept in [
            r#"("100644", "100644", "R100", &["old.rs"])"#,
            r"<sha> R100\0old\0new",
            "roadmap N31 and B10",
            "U+E000 and M365",
            "R1000 rows",
            "plan P4c-R100",
            "x_R097_",
            // On the keep-list.
            "EBU R128 loudness",
            "a rename at R100",
            "`R100`",
        ] {
            assert!(private_ids(kept).is_empty(), "{kept}");
        }
    }

    #[test] // plan DF: private ids
    fn a_message_gets_no_quote_pass_and_an_id_split_across_lines_is_found() {
        let id = cat(&["M", "-96"]);
        let quoted = format!("fix \"{id}\"");
        assert!(private_ids(&quoted).is_empty(), "a file line keeps it");
        assert_eq!(message_ids(&quoted), [(1, id.clone())]);
        // A plan 6c label too.
        let six = cat(&["6", "c-sample-label"]);
        let quoted = format!("let label = \"{six}\";");
        assert!(private_ids(&quoted).is_empty(), "a file line keeps it");
        assert_eq!(message_ids(&quoted), [(1, six)]);
        let label = cat(&["T9", "7-made-up-rule"]);
        let (head, tail) = label.split_at(4);
        let wrapped = format!("Say it plainly, as {head}\n{tail} asks.\n");
        assert_eq!(message_ids(&wrapped), [(1, label)]);
        assert!(message_ids("a well-\nknown word\n").is_empty());
    }

    #[test] // plan DF: private ids
    fn the_range_checks_its_net_diff_names_and_every_commit_message_for_private_ids() {
        let r = Repo::new();
        let on_base = cat(&["Q", "92"]);
        r.write("old.md", format!("ruling {on_base}\n").as_bytes());
        let base = r.commit("base");
        let gone = cat(&["K", "-98"]);
        r.write("gone.md", format!("fix {gone}\n").as_bytes());
        r.commit("add a line");
        r.write("gone.md", b"fixed\n");
        let in_file = cat(&["T9", "8-sample-cut"]);
        r.write("new.md", format!("one\nper {in_file}\n").as_bytes());
        let in_name = cat(&["T9", "6-sample-name"]);
        r.write(&format!("notes-{in_name}.md"), b"clean\n");
        let in_message = cat(&["M", "-96"]);
        r.commit(&format!("Say it plainly\n\nreview fix {in_message}\n"));
        let found = scan(&r.dir, &Mode::Range(format!("{base}..HEAD")), &none()).unwrap();
        let text = rendered(&found);
        let ids: Vec<(&str, &What)> = found
            .iter()
            .filter(|f| matches!(f.what, What::PrivateId(_)))
            .map(|f| (f.place.as_str(), &f.what))
            .collect();
        let head = r.git(&["rev-parse", "--short=7", "HEAD"]);
        let place = format!("commit {head} message line 3");
        let name = format!("notes-{in_name}.md (file name)");
        assert_eq!(
            ids,
            [
                (place.as_str(), &What::PrivateId(in_message)),
                (name.as_str(), &What::PrivateId(in_name)),
                ("new.md:2", &What::PrivateId(in_file)),
            ],
            "{text}"
        );
        // An id on the base, or one the range added and removed again, is not the range's.
        assert!(!text.contains(&on_base) && !text.contains(&gone), "{text}");
        // A single revision gets no private-id check.
        let all = scan(&r.dir, &Mode::Range("HEAD".into()), &none()).unwrap();
        assert!(
            !all.iter().any(|f| matches!(f.what, What::PrivateId(_))),
            "{}",
            rendered(&all)
        );
    }

    #[test] // plan DF: private ids
    fn the_range_reads_a_utf16_file_and_one_git_calls_binary() {
        let r = Repo::new();
        let base = r.commit("base");
        let id = cat(&["T9", "7-made-up-rule"]);
        r.write("wide.md", &utf16le(&format!("per {id}\n"), true));
        r.write(".gitattributes", b"*.txt -diff\n");
        r.write("plain.txt", format!("per {id}\n").as_bytes());
        r.commit("Add");
        let found = scan(&r.dir, &Mode::Range(format!("{base}..HEAD")), &none()).unwrap();
        let places: Vec<&str> = found
            .iter()
            .filter(|f| f.what == What::PrivateId(id.clone()))
            .map(|f| f.place.as_str())
            .collect();
        assert!(places.contains(&"plain.txt:1"), "{places:?}");
        assert!(
            places.iter().any(|p| p.starts_with("wide.md:1 (UTF-16LE")),
            "{places:?}"
        );
    }

    #[test] // plan RF: private ids
    fn a_file_that_is_not_text_gives_no_private_id_in_the_range_the_push_or_the_tree() {
        let r = Repo::new();
        let base = r.commit("base");
        let id = cat(&["T9", "7-made-up-rule"]);
        // A picture whose bytes happen to spell an id, as UTF-8 and as UTF-16.
        let mut picture = format!("\u{89}PNG\0\nper {id}\n").into_bytes();
        picture.extend(utf16le(&format!("\nper {id}\n"), false));
        r.write("picture.png", &picture);
        let head = r.commit("Add a picture");
        let ids = |mode: &Mode| -> Vec<Finding> {
            let mut found = scan(&r.dir, mode, &none()).unwrap();
            found.retain(|f| matches!(f.what, What::PrivateId(_)));
            found
        };
        assert_eq!(ids(&Mode::Tree("HEAD".into())), []);
        assert_eq!(ids(&Mode::Range(format!("{base}..HEAD"))), []);
        assert_eq!(pushed_ids(&r, &range(&base, &head)), []);
        // Its name is still read.
        r.write(&format!("{id}.png"), &picture);
        r.commit("Add another");
        let found = ids(&Mode::Range(format!("{base}..HEAD")));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].place, format!("{id}.png (file name)"));
    }

    #[test] // plan RF: private ids
    fn the_tree_holds_a_private_id_in_a_text_file_or_a_file_name() {
        let r = Repo::new();
        let label = cat(&["T9", "7-made-up-rule"]);
        let finding = cat(&["M", "-97"]);
        r.write(
            "notes.md",
            format!("# Notes\nper {label}\n\nas {finding} says, and {label}\n").as_bytes(),
        );
        r.write("wide.md", &utf16le(&format!("one\nper {label}\n"), true));
        r.write(&format!("{finding}-table.bin"), b"\0");
        // A quoted label is a code value in a file, as in the range.
        r.write("code.rs", format!("let id = \"{label}\";\n").as_bytes());
        // Bytes that spell a label by chance: a file with a zero byte is not text.
        r.write("chance.bin", format!("\0\nper {label}\n").as_bytes());
        r.commit("Add");
        let mut found: Vec<(String, String)> = scan(&r.dir, &Mode::Tree("HEAD".into()), &none())
            .unwrap()
            .into_iter()
            .map(|f| match f.what {
                What::PrivateId(id) => (f.place, id),
                other => panic!("{}: {other}", f.place),
            })
            .collect();
        found.sort();
        let at = |place: &str, id: &str| (place.to_string(), id.to_string());
        let mut expected = [
            at(&format!("{finding}-table.bin (file name)"), &finding),
            at("notes.md:2", &label),
            at("notes.md:4", &finding),
            at("notes.md:4", &label),
            at("wide.md:2 (UTF-16LE)", &label),
        ];
        expected.sort();
        assert_eq!(found, expected);
    }

    #[test] // plan RF: private ids
    fn text_has_no_zero_byte_or_starts_with_a_utf16_mark() {
        for text in [
            b"".to_vec(),
            b"plain\n".to_vec(),
            vec![0xE9, 0xFF],
            utf16le("wide", true),
            vec![0xFE, 0xFF, 0, b'w'],
        ] {
            assert!(is_text(&text), "{text:?}");
        }
        for other in [b"a\0b".to_vec(), utf16le("wide", false)] {
            assert!(!is_text(&other), "{other:?}");
        }
    }

    /// The private ids a push's scan finds, as `(place, id)`.
    fn pushed_ids(r: &Repo, push: &PushScan) -> Vec<(String, String)> {
        scan_push(&r.dir, push, &none())
            .unwrap()
            .into_iter()
            .filter_map(|f| match f.what {
                What::PrivateId(id) => Some((f.place, id)),
                _ => None,
            })
            .collect()
    }

    fn new_branch(head: &str, exclude: Vec<String>) -> PushScan {
        new_branch_to("feature", head, exclude)
    }

    fn new_branch_to(branch: &str, head: &str, exclude: Vec<String>) -> PushScan {
        PushScan::NewBranch {
            remote_ref: format!("refs/heads/{branch}"),
            head: head.into(),
            exclude,
        }
    }

    #[test] // plan DF: private ids
    fn a_push_checks_each_commit_it_publishes_for_private_ids() {
        let r = Repo::new();
        // What the remote has already, in a file and in a message, is not looked at again.
        let (old_file, old_message) = (cat(&["Q", "92"]), cat(&["K", "-98"]));
        r.write("old.md", format!("ruling {old_file}\n").as_bytes());
        let remote = r.commit(&format!("Old\n\nfix {old_message}\n"));
        r.write("new.md", b"one\n");
        let clean = r.commit("Clean");
        assert_eq!(pushed_ids(&r, &range(&remote, &clean)), []);
        // An id on a line the push adds is refused.
        let in_file = cat(&["T9", "8-sample-cut"]);
        r.write("new.md", format!("one\nper {in_file}\n").as_bytes());
        let added = r.commit("Add a line");
        let line = (
            format!("new.md:2 (commit {})", short(&added)),
            in_file.clone(),
        );
        assert_eq!(
            pushed_ids(&r, &range(&remote, &added)),
            std::slice::from_ref(&line)
        );
        // Taken out again within the same push, it is still published by it: refused.
        r.write("new.md", b"one\n");
        let in_message = cat(&["M", "-96"]);
        let head = r.commit(&format!("Say it plainly\n\nreview fix {in_message}\n"));
        let message = (
            format!("commit {} message line 3", short(&head)),
            in_message,
        );
        let want = [message.clone(), line.clone()];
        assert_eq!(pushed_ids(&r, &range(&remote, &head)), want);
        // A new branch: the same, past what the remote has.
        assert_eq!(
            pushed_ids(&r, &new_branch(&head, vec![remote.clone()])),
            want
        );
        // When the remote has nothing, all of it is new, the old ids included.
        let all = pushed_ids(&r, &new_branch(&head, vec![]));
        assert!(
            all.iter().any(|(_, id)| *id == old_file)
                && all.iter().any(|(_, id)| *id == old_message),
            "{all:?}"
        );
    }

    #[test] // plan DF: private ids
    fn a_pushed_name_is_checked_for_private_ids() {
        let r = Repo::new();
        let base = r.commit("Base");
        let id = cat(&["T9", "6-sample-name"]);
        r.write(&format!("notes/{id}.md"), b"clean\n");
        let named = r.commit("Add notes");
        let found = pushed_ids(&r, &range(&base, &named));
        assert_eq!(
            found,
            [(
                format!("notes/{id}.md (file name, commit {})", short(&named)),
                id.clone()
            )]
        );
        // A rename gives a new name too.
        r.git(&["mv", &format!("notes/{id}.md"), "notes/plain.md"]);
        let renamed = r.commit("Rename");
        assert_eq!(pushed_ids(&r, &range(&named, &renamed)), []);
        // The pushed branch's name.
        let found = pushed_ids(&r, &range_to(&id, &named, &renamed, vec![]));
        assert_eq!(found, [(format!("pushed ref name refs/heads/{id}"), id)]);
    }

    #[test] // plan DF: private ids
    fn a_mergetag_header_is_read_as_a_message() {
        let r = Repo::new();
        let base = r.commit("Base");
        r.write("side.md", b"side\n");
        let side = r.commit("Side");
        // A merge whose `mergetag` header embeds a tag with an id in its message, as git writes
        // one for a signed tag merged in.
        let id = cat(&["M", "-97"]);
        let tree = r.git(&["rev-parse", &format!("{side}^{{tree}}")]);
        let who = "Fixture <12345+fixture@users.noreply.github.com> 1797917576 +0000";
        let raw = format!(
            "tree {tree}\nparent {base}\nparent {side}\nauthor {who}\ncommitter {who}\n\
             mergetag object {side}\n type commit\n tag v9\n tagger {who}\n \n Side release\n \n \
             fix {id}\n\nMerge the side release\n"
        );
        let mut child = r
            .cmd(&["hash-object", "-t", "commit", "-w", "--stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(raw.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        let merge = String::from_utf8_lossy(&out.stdout).trim().to_string();
        assert!(is_sha(&merge), "{merge}");
        let found = pushed_ids(&r, &range(&base, &merge));
        assert!(
            found
                .iter()
                .any(|(p, i)| *i == id
                    && p.starts_with(&format!("commit {} mergetag", short(&merge)))),
            "{found:?}"
        );
        let found = scan(&r.dir, &Mode::Range(format!("{base}..{merge}")), &none()).unwrap();
        assert!(
            found.iter().any(|f| f.what == What::PrivateId(id.clone())),
            "{}",
            rendered(&found)
        );
    }

    #[test] // plan DF: private ids
    fn a_reworded_push_keeps_what_the_remote_had_and_refuses_what_is_new() {
        let r = Repo::new();
        let base = r.commit("Base");
        // On the remote already: a line with an id, added by a commit that the reword replaces,
        // in a text file and in a UTF-16 file.
        let old = cat(&["T9", "8-sample-cut"]);
        r.write("notes.md", format!("per {old}\r\n").as_bytes());
        r.write("wide.md", &utf16le(&format!("per {old}\n"), true));
        let tip = r.commit("Add notes");
        r.git(&["checkout", "-q", "-b", "reworded", &base]);
        r.write("notes.md", format!("per {old}\r\n").as_bytes());
        r.write("wide.md", &utf16le(&format!("per {old}\n"), true));
        let reworded = r.commit("Add the notes");
        assert_eq!(pushed_ids(&r, &range(&tip, &reworded)), []);
        // A new line with an id, and an id in a reworded message, are refused.
        let new = cat(&["T9", "7-made-up-rule"]);
        r.write("notes.md", format!("per {old}\r\nand {new}\r\n").as_bytes());
        let in_message = cat(&["C-R", "907"]);
        let head = r.commit(&format!("More notes\n\nper {in_message}\n"));
        assert_eq!(
            pushed_ids(&r, &range(&tip, &head)),
            [
                (
                    format!("commit {} message line 3", short(&head)),
                    in_message
                ),
                (format!("notes.md:2 (commit {})", short(&head)), new),
            ]
        );
    }

    #[test] // plan DF: private ids
    fn a_push_is_never_refused_for_what_main_already_holds() {
        let r = Repo::new();
        r.write("main.md", b"main\n");
        let fork = r.commit("Main");
        r.git(&["checkout", "-q", "-b", "feature"]);
        r.write("mine.md", b"mine\n");
        let pushed = r.commit("Mine");
        // Main moves on with an old id in a file (with CRLF line ends), in a UTF-16 file and in
        // a message, and is fetched.
        r.git(&["checkout", "-q", &fork]);
        let (in_file, in_message) = (cat(&["Q", "92"]), cat(&["K", "-98"]));
        r.write(
            "main.md",
            format!("main\r\nruling {in_file}\r\n").as_bytes(),
        );
        r.write("wide.md", &utf16le(&format!("ruling {in_file}\n"), true));
        let main = r.commit(&format!("Main again\n\nfix {in_message}\n"));
        r.git(&["update-ref", "refs/remotes/origin/main", &main]);
        let own = cat(&["T9", "8-sample-cut"]);
        let own_at = |c: &str| (format!("own.md:1 (commit {})", short(c)), own.clone());
        // Rebased onto the newer main: main's commit is left out, the branch's own id isn't.
        r.git(&["checkout", "-q", "-b", "rebased", &main]);
        r.write("mine.md", b"mine\n");
        let rebased = r.commit("Mine");
        assert_eq!(pushed_ids(&r, &range(&pushed, &rebased)), []);
        r.write("own.md", format!("{own}\n").as_bytes());
        let ahead = r.commit("Own");
        assert_eq!(pushed_ids(&r, &range(&pushed, &ahead)), [own_at(&ahead)]);
        // Main merged in: the same, the CRLF and UTF-16 lines included.
        r.git(&["checkout", "-q", "feature"]);
        r.git(&["merge", "-q", "--no-ff", "--no-edit", &main]);
        let merged = r.git(&["rev-parse", "HEAD"]);
        assert_eq!(pushed_ids(&r, &range(&pushed, &merged)), []);
        r.write("own.md", format!("{own}\n").as_bytes());
        let ahead = r.commit("Own");
        assert_eq!(pushed_ids(&r, &range(&pushed, &ahead)), [own_at(&ahead)]);
        // A new branch cut from main, when this clone lacks the remote's newest main tip (so no
        // remote tip is left out): origin/main still is.
        r.git(&["checkout", "-q", "-b", "fresh", &main]);
        r.write("fresh.md", b"fresh\n");
        let fresh = r.commit("Fresh");
        assert_eq!(pushed_ids(&r, &new_branch(&fresh, vec![])), []);
        // Without origin/main, main's commits are the push's own and are refused.
        r.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
        let found = pushed_ids(&r, &range(&pushed, &merged));
        assert!(
            found.iter().any(|(_, id)| *id == in_file)
                && found.iter().any(|(_, id)| *id == in_message),
            "{found:?}"
        );
    }

    #[test] // plan DF: private ids
    fn a_branch_that_merged_another_pushed_branch_is_refused_only_for_its_own_lines() {
        let r = Repo::new();
        r.write("a.md", b"start\n");
        let base = r.commit("Base");
        // Another branch, published already, with an id of its own.
        r.git(&["checkout", "-q", "-b", "other"]);
        let theirs = cat(&["T9", "6-sample-name"]);
        r.write("other.md", format!("per {theirs}\n").as_bytes());
        let other = r.commit(&format!("Other\n\nper {theirs}\n"));
        r.git(&["checkout", "-q", "-b", "feature", &base]);
        r.write("mine.md", b"mine\n");
        let pushed = r.commit("Mine");
        r.git(&["merge", "-q", "--no-ff", "--no-edit", "other"]);
        let merged = r.git(&["rev-parse", "HEAD"]);
        let tips = vec![other.clone(), pushed.clone()];
        let push = |head: &str| range_to("feature", &pushed, head, tips.clone());
        assert_eq!(pushed_ids(&r, &push(&merged)), []);
        // The other rules still read the merged branch's commits.
        let all = scan_push(&r.dir, &push(&merged), &deny(&theirs)).unwrap();
        assert!(
            all.iter().any(|f| matches!(f.what, What::Denylist(_))),
            "{}",
            rendered(&all)
        );
        // An id in the merge's own lines is refused.
        r.git(&["checkout", "-q", "-b", "resolved", &pushed]);
        r.write("a.md", b"mine\n");
        r.commit("Change a");
        r.git(&["checkout", "-q", "-b", "other2", &other]);
        r.write("a.md", b"theirs\n");
        let other2 = r.commit("Change a too");
        r.git(&["checkout", "-q", "resolved"]);
        let out = r
            .cmd(&["merge", "-q", "--no-edit", "other2"])
            .output()
            .unwrap();
        assert!(!out.status.success(), "the merge conflicts");
        let mine = cat(&["T9", "7-made-up-rule"]);
        r.write("a.md", format!("both, per {mine}\n").as_bytes());
        let merge = r.commit("Merge other2");
        let tips = vec![other2, pushed.clone()];
        let found = pushed_ids(&r, &range_to("feature", &pushed, &merge, tips));
        assert_eq!(
            found,
            [(format!("a.md:1 (commit {})", short(&merge)), mine)]
        );
    }

    #[test] // plan DF: private ids
    fn a_pushed_tags_message_is_checked_for_private_ids() {
        let r = Repo::new();
        let base = r.commit("Base");
        r.commit("Next");
        let id = cat(&["M", "-96"]);
        r.git(&["tag", "-a", "v1", "-m", &format!("Release\n\nfix {id}")]);
        let tag = r.git(&["rev-parse", "v1"]);
        let push = PushScan::Range {
            remote_ref: "refs/tags/v1".into(),
            base,
            head: tag.clone(),
            tips: vec![],
        };
        let found = pushed_ids(&r, &push);
        assert!(
            found.contains(&(format!("tag {} message line 3", short(&tag)), id)),
            "{found:?}"
        );
    }

    // ---- the workflows in use: a clean push passes, with the names in use ------------------

    #[test] // plan DF: private ids
    fn a_clean_new_branch_passes() {
        let r = Repo::new();
        let main = r.commit("Main");
        r.git(&["update-ref", "refs/remotes/origin/main", &main]);
        r.git(&["checkout", "-q", "-b", "docs-comfyui-coverage"]);
        r.write("docs/research-comfyui-coverage.md", b"# Coverage\n");
        let head = r.commit("Add the coverage research");
        let push = new_branch_to("docs-comfyui-coverage", &head, vec![main.clone()]);
        assert!(scan_push(&r.dir, &push, &none()).unwrap().is_empty());
        // Plan 6c's names, in a file's name and lines, a message and the branch's name.
        r.write(
            "docs/superpowers/plans/2026-12-19-plan-6c-backups.md",
            b"Branches plan-6c and plan-6c-v2.\n",
        );
        let head = r.commit("Plan the backups on plan-6c-v2\n\nAfter plan-6c merges.\n");
        let push = new_branch_to("plan-6c-v2", &head, vec![main]);
        assert!(scan_push(&r.dir, &push, &none()).unwrap().is_empty());
    }

    #[test] // plan DF: private ids
    fn a_clean_rebased_branch_passes() {
        let r = Repo::new();
        let fork = r.commit("Main");
        r.git(&["checkout", "-q", "-b", "plan-6c"]);
        r.write("a.md", b"a\n");
        let pushed = r.commit("Plan work");
        r.git(&["checkout", "-q", &fork]);
        r.write("main.md", b"main\n");
        let main = r.commit("Main again");
        r.git(&["update-ref", "refs/remotes/origin/main", &main]);
        r.git(&["checkout", "-q", "-b", "plan-6c-v2", &main]);
        r.write("a.md", b"a\n");
        let rebased = r.commit("Plan work");
        let push = range_to(
            "plan-6c",
            &pushed,
            &rebased,
            vec![pushed.clone(), main.clone()],
        );
        assert!(scan_push(&r.dir, &push, &none()).unwrap().is_empty());
        let push = new_branch_to("plan-6c-v2", &rebased, vec![pushed, main]);
        assert!(scan_push(&r.dir, &push, &none()).unwrap().is_empty());
    }

    #[test] // plan DF: private ids
    fn a_clean_branch_that_merged_main_passes() {
        let r = Repo::new();
        let fork = r.commit("Main");
        r.git(&["checkout", "-q", "-b", "plan-6c-v2"]);
        r.write("a.md", b"a\n");
        let pushed = r.commit("Plan work");
        r.git(&["checkout", "-q", &fork]);
        r.write("main.md", b"main\r\n");
        let main = r.commit("Main again");
        r.git(&["update-ref", "refs/remotes/origin/main", &main]);
        r.git(&["checkout", "-q", "plan-6c-v2"]);
        r.git(&["merge", "-q", "--no-ff", "--no-edit", &main]);
        let merged = r.git(&["rev-parse", "HEAD"]);
        let push = range_to("plan-6c-v2", &pushed, &merged, vec![pushed.clone(), main]);
        assert!(scan_push(&r.dir, &push, &none()).unwrap().is_empty());
    }

    #[test] // plan DF: private ids
    fn a_clean_branch_that_merged_another_pushed_branch_passes() {
        let r = Repo::new();
        let base = r.commit("Main");
        r.git(&["checkout", "-q", "-b", "plan-df"]);
        r.write("df.md", b"df\n");
        let df = r.commit("Diagnostics work");
        r.git(&["checkout", "-q", "-b", "plan-6c", &base]);
        r.write("6c.md", b"6c\n");
        let pushed = r.commit("Panel work");
        r.git(&["merge", "-q", "--no-ff", "--no-edit", "plan-df"]);
        let merged = r.git(&["rev-parse", "HEAD"]);
        let push = range_to("plan-6c", &pushed, &merged, vec![df, pushed.clone(), base]);
        assert!(scan_push(&r.dir, &push, &none()).unwrap().is_empty());
    }

    #[test] // plan DF: private ids
    fn a_clean_reworded_force_push_passes() {
        let r = Repo::new();
        let main = r.commit("Main");
        r.git(&["update-ref", "refs/remotes/origin/main", &main]);
        r.git(&["checkout", "-q", "-b", "plan-df"]);
        // The remote's history holds an old id in a file line and in a message.
        let old = cat(&["T9", "8-sample-cut"]);
        r.write("notes.md", format!("per {old}\n").as_bytes());
        r.write("docs/research-comfyui-coverage.md", b"# Coverage\n");
        let old_tip = r.commit(&format!("Notes\n\nper {old}\n"));
        // Reworded: the same tree, a message in plain words.
        r.git(&["checkout", "-q", "-b", "reworded", &main]);
        r.write("notes.md", format!("per {old}\n").as_bytes());
        r.write("docs/research-comfyui-coverage.md", b"# Coverage\n");
        let head = r.commit("Notes\n\nper the store's cut rule\n");
        let push = range_to("plan-df", &old_tip, &head, vec![old_tip.clone(), main]);
        assert!(scan_push(&r.dir, &push, &none()).unwrap().is_empty());
    }

    /// No tracked file of this repository, as it lies in the work folder, holds a private label,
    /// and no file name does. It needs no denylist, so every run of the tests checks it.
    #[test] // plan RF: private ids
    fn no_tracked_file_holds_a_private_label() {
        let root = workspace_root();
        let listed = git(&root, &["ls-files", "-z"]).unwrap();
        let mut read = 0;
        let mut found = Vec::new();
        for path in String::from_utf8_lossy(&listed).split_terminator('\0') {
            for id in ids_in(path, false) {
                found.push(format!("{path} (file name): {id}"));
            }
            let bytes = match std::fs::read(root.join(path)) {
                Ok(bytes) => bytes,
                // Deleted from the work folder but not from the index: it has only its name.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => panic!("{path}: {e}"),
            };
            read += 1;
            for t in text_ids(&bytes) {
                found.push(format!("{path}:{}{}: {}", t.line_no, t.reading, t.id));
            }
        }
        assert!(read > 1000, "only {read} files read");
        assert!(
            found.is_empty(),
            "{} private labels in tracked files; say what each means in plain words:\n{}",
            found.len(),
            found.join("\n")
        );
    }

    /// The spec and every plan doc hold no public id that the check takes for a private one.
    #[test] // plan DF: private ids
    fn the_spec_and_plan_docs_hold_no_public_id_the_check_flags() {
        let root = workspace_root();
        let mut docs = 0;
        let mut found = Vec::new();
        for dir in ["docs/superpowers/specs", "docs/superpowers/plans"] {
            for entry in std::fs::read_dir(root.join(dir)).unwrap() {
                let path = entry.unwrap().path();
                if path.extension().is_none_or(|e| e != "md") {
                    continue;
                }
                docs += 1;
                let text = std::fs::read_to_string(&path).unwrap();
                let mut ids: Vec<String> = Vec::new();
                for line in text.lines() {
                    for id in private_ids(line) {
                        if !ids.contains(&id) {
                            ids.push(id);
                        }
                    }
                }
                if !ids.is_empty() {
                    found.push(format!("{}: {ids:?}", path.display()));
                }
            }
        }
        assert!(docs > 10, "only {docs} docs read");
        assert!(found.is_empty(), "{found:#?}");
    }
}
