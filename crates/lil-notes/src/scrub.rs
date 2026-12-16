//! ARCH-121's substitution for what a note captures from the app (QA-093; Task 5's review M-2):
//! every string read from the app (visible and selected text, `props` strings, labels, event-log
//! and diagnostics rows, app-log lines) goes through [`Scrubber::text`] before it reaches
//! `note.json` or `note.md`. The owner's own note text and replies are never scrubbed.
//!
//! It follows the diagnostics bundle's rules (`lil-core`'s `redact`), which `lil_qt` can't call
//! (it doesn't depend on `lil-core`), over plain text, in the bundle's order:
//! 0. **Names**: each Claude Code profile label and profile folder (`config_dir`) the caller
//!    gives ([`Terms`]), as written or JSON-escaped: `<redacted>`;
//! 1. **The user-profile folder**, long and 8.3 short form, in any letter case, any run of `\`
//!    or `/` as a separator, with or without a `\\?\` prefix: `%USERPROFILE%`;
//! 2. **SIDs** (`S-1-<n>-<n>…`, starting a word): `<sid>`;
//! 3. **Well-known secret formats** starting a word (GitHub, Hugging Face, Anthropic and OpenAI,
//!    age, Slack and AWS keys, and JWT-shaped tokens): `<redacted>`;
//! 4. **E-mail addresses**: `<redacted>`;
//! 5. **The account name** (the profile folder's last part, 4 characters or more): `<user>`;
//! 6. **The computer name** (its NetBIOS and DNS names and their machine-id spellings):
//!    `<machine>`;
//! 7. **Values under scrub-word keys** (`KEY`, `TOKEN`, `SECRET`, `PASSWORD`, `PASSWD`,
//!    `CREDENTIAL`, `AUTH`, upper-cased) after `=` or `:`: a quoted string or a word,
//!    `<redacted>`.
//!
//! A known literal of 6 characters or more goes wherever it is; a shorter one only as a whole
//! word. The bundle's further steps (decoding escapes, terminal control sequences, secrets glued
//! to a word, Credential Manager targets, `open/` payloads) are not repeated: what a QML part
//! shows is plain text. `tests/data/scrub-vectors.json` holds cases that both this and the
//! bundle's redactor must turn into the same text, so the two can't drift.

use serde_json::Value;

/// What the user-profile folder becomes.
pub const PROFILE: &str = "%USERPROFILE%";
/// What the computer name becomes.
pub const MACHINE: &str = "<machine>";
/// What the account name becomes.
pub const USER: &str = "<user>";
/// What a SID becomes.
pub const SID: &str = "<sid>";
/// What a secret or an address becomes.
pub const REDACTED: &str = "<redacted>";

const PLACEHOLDERS: [&str; 5] = [PROFILE, REDACTED, USER, MACHINE, SID];
const ANYWHERE_CHARS: usize = 6;
const SCRUB_WORDS: [&str; 7] = [
    "KEY",
    "TOKEN",
    "SECRET",
    "PASSWORD",
    "PASSWD",
    "CREDENTIAL",
    "AUTH",
];

/// A secret format: its prefix, what its body may hold, its body's shortest length.
type Token = (&'static str, fn(u8) -> bool, usize);

/// Well-known secret formats.
const TOKENS: &[Token] = &[
    ("github_pat_", alnum_under, 20),
    ("ghp_", alnum, 20),
    ("gho_", alnum, 20),
    ("ghu_", alnum, 20),
    ("ghs_", alnum, 20),
    ("ghr_", alnum, 20),
    ("hf_", alnum, 20),
    ("sk-ant-", alnum_dash_under, 16),
    ("sk-", alnum_dash_under, 16),
    ("AGE-SECRET-KEY-1", upper_digit, 50),
    ("xoxa-", alnum_dash_under, 10),
    ("xoxb-", alnum_dash_under, 10),
    ("xoxp-", alnum_dash_under, 10),
    ("xoxr-", alnum_dash_under, 10),
    ("AKIA", upper_digit, 16),
];

/// What a note is scrubbed of beyond the fixed rules, given as `lil-core`'s `Redactor` takes it
/// (ARCH-121): the Claude Code profile labels and folders, the user-profile folder and the
/// computer's names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Terms {
    /// The Claude Code profile labels (`{id, label, config_dir}`, AI-088).
    pub labels: Vec<String>,
    /// The user-profile folder.
    pub profile_dir: Option<String>,
    /// The computer name (`COMPUTERNAME`).
    pub machine: Option<String>,
    /// Other names of the computer (its DNS host name).
    pub machine_names: Vec<String>,
    /// Other names scrubbed as the labels are (each profile's `config_dir`).
    pub names: Vec<String>,
}

/// The substitution for one PC: its profile folder's forms, account name and computer names.
#[derive(Debug, Clone, Default)]
pub struct Scrubber {
    /// The labels and other names, as written and JSON-escaped, longest first.
    words: Vec<String>,
    /// The profile folder's forms (drive letter, folder names), longest first.
    profiles: Vec<(Option<u8>, Vec<String>)>,
    user: Option<String>,
    /// The computer's names, lower-cased and as machine ids, longest first.
    machines: Vec<String>,
}

impl Scrubber {
    /// The substitution for `terms`, with `short`, the profile folder's 8.3 form, when it has one.
    pub fn new(terms: &Terms, short: Option<&str>) -> Self {
        let mut profiles = Vec::new();
        for path in [terms.profile_dir.as_deref(), short].into_iter().flatten() {
            if let Some(form) = parse_profile(path.trim_start_matches(r"\\?\"))
                && !profiles.contains(&form)
            {
                profiles.push(form);
            }
        }
        let user = profiles
            .first()
            .and_then(|(_, parts)| parts.last())
            .filter(|p| p.chars().count() >= 4)
            .cloned();
        profiles.sort_by_key(|(_, parts)| std::cmp::Reverse(form_len(parts)));
        let mut machines: Vec<String> = Vec::new();
        for name in terms
            .machine
            .iter()
            .chain(&terms.machine_names)
            .filter(|m| !m.is_empty())
        {
            for form in [name.to_lowercase(), lil_platform::machine_id_from(name)] {
                if !machines.contains(&form) {
                    machines.push(form);
                }
            }
        }
        machines.sort_by_key(|m| std::cmp::Reverse(m.len()));
        let mut words: Vec<String> = Vec::new();
        let names = terms.names.iter().map(|n| path_literal(n));
        for name in terms.labels.iter().cloned().chain(names) {
            if name.trim().is_empty() {
                continue;
            }
            let escaped = serde_json::to_string(&name).unwrap_or_default();
            let escaped = escaped
                .strip_prefix('"')
                .and_then(|e| e.strip_suffix('"'))
                .unwrap_or_default()
                .to_string();
            for form in [name.clone(), escaped] {
                if !form.is_empty() && !words.iter().any(|w| same_text(w, &form)) {
                    words.push(form);
                }
            }
        }
        words.sort_by_key(|w| std::cmp::Reverse(w.len()));
        Scrubber {
            words,
            profiles,
            user,
            machines,
        }
    }

    /// The substitution for this process's PC: `env`'s profile folder and computer names, and
    /// the Claude Code profile `labels` and folders (`names`) the caller knows.
    pub fn for_env(env: &lil_platform::Env, labels: &[String], names: &[String]) -> Self {
        let profile = env.user_profile();
        let short = lil_platform::fs::short_name(&profile)
            .ok()
            .map(|p| p.to_string_lossy().into_owned());
        let terms = Terms {
            labels: labels.to_vec(),
            profile_dir: Some(profile.to_string_lossy().into_owned()),
            machine: env.computer_name(),
            machine_names: env.dns_host_name().into_iter().collect(),
            names: names.to_vec(),
        };
        Scrubber::new(&terms, short.as_deref())
    }

    /// `s` with the substitution made (module docs).
    pub fn text(&self, s: &str) -> String {
        let mut s = s.to_string();
        for word in &self.words {
            s = replace_literal(&s, word, REDACTED);
        }
        let s = self.profile(&s);
        let s = sids(&s);
        let s = tokens(&s);
        let mut s = emails(&s);
        if let Some(user) = &self.user {
            s = replace_literal(&s, user, USER);
        }
        for form in &self.machines {
            s = replace_literal(&s, form, MACHINE);
        }
        keys(&s)
    }

    /// Every string in `value`, keys of objects included, substituted in place.
    pub fn value(&self, value: &mut Value) {
        match value {
            Value::String(s) => *s = self.text(s),
            Value::Array(items) => items.iter_mut().for_each(|v| self.value(v)),
            Value::Object(map) => {
                let taken = std::mem::take(map);
                for (key, mut v) in taken {
                    self.value(&mut v);
                    map.insert(self.text(&key), v);
                }
            }
            _ => {}
        }
    }

    fn profile(&self, s: &str) -> String {
        if self.profiles.is_empty() {
            return s.to_string();
        }
        let b = s.as_bytes();
        let mut out = String::with_capacity(s.len());
        let (mut i, mut kept) = (0, 0);
        while i < b.len() {
            let candidate = b[i] == b'\\'
                || b[i] == b'/'
                || (b[i].is_ascii_alphabetic() && b.get(i + 1) == Some(&b':'));
            if candidate
                && let Some(end) = self
                    .profiles
                    .iter()
                    .find_map(|(drive, parts)| profile_at(s, i, *drive, parts))
            {
                out.push_str(&s[kept..i]);
                out.push_str(PROFILE);
                i = end;
                kept = end;
                continue;
            }
            i += 1;
        }
        out.push_str(&s[kept..]);
        out
    }
}

fn parse_profile(path: &str) -> Option<(Option<u8>, Vec<String>)> {
    let path = path.replace('/', "\\");
    let mut segments = path.split('\\').filter(|s| !s.is_empty()).peekable();
    let drive = match segments.peek() {
        Some(first) if first.len() == 2 && first.as_bytes()[1] == b':' => {
            let letter = first.as_bytes()[0].to_ascii_lowercase();
            segments.next();
            letter.is_ascii_alphabetic().then_some(letter)
        }
        _ => None,
    };
    let parts: Vec<String> = segments.map(str::to_string).collect();
    (!parts.is_empty()).then_some((drive, parts))
}

fn form_len(parts: &[String]) -> usize {
    parts.iter().map(String::len).sum::<usize>() + parts.len()
}

/// The end of the profile folder form in `s` from byte `i`, as the bundle matches it.
fn profile_at(s: &str, i: usize, drive: Option<u8>, parts: &[String]) -> Option<usize> {
    let b = s.as_bytes();
    let mut j = i;
    let mut prefixed = false;
    if let Some(lead) = separator_at(b, j)
        && b.get(j + lead) == Some(&b'?')
        && let Some(tail) = separator_at(b, j + lead + 1)
    {
        j += lead + 1 + tail;
        prefixed = true;
    }
    if let Some(drive) = drive {
        if b.get(j).map(u8::to_ascii_lowercase) == Some(drive) && b.get(j + 1) == Some(&b':') {
            j += 2;
        } else if prefixed {
            return None;
        }
    }
    for part in parts {
        j += separator_at(b, j)?;
        j = match_literal(s, j, part)?;
    }
    (form_len(parts) >= ANYWHERE_CHARS || name_ends_at(s, j)).then_some(j)
}

/// Whether a folder or file name can't go on at byte `j` of `s`.
fn name_ends_at(s: &str, j: usize) -> bool {
    let mut rest = s[j..].chars();
    match rest.next() {
        None => true,
        Some(c) if word_char(c) => false,
        Some('.' | '-' | '~') => !rest.next().is_some_and(word_char),
        Some(_) => true,
    }
}

fn separator_at(b: &[u8], j: usize) -> Option<usize> {
    let run = b
        .get(j..)?
        .iter()
        .take_while(|c| matches!(c, b'\\' | b'/'))
        .count();
    (run > 0).then_some(run)
}

/// The end of `literal` in `s` from byte `j`, in any letter case, a run of `\` or `/` in it
/// matching any such run.
fn match_literal(s: &str, mut j: usize, literal: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut want = literal.chars().peekable();
    while let Some(c) = want.next() {
        if matches!(c, '\\' | '/') {
            while want.next_if(|c| matches!(c, '\\' | '/')).is_some() {}
            j += separator_at(b, j)?;
            continue;
        }
        let got = s.get(j..)?.chars().next()?;
        if !got.to_lowercase().eq(c.to_lowercase()) {
            return None;
        }
        j += got.len_utf8();
    }
    Some(j)
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether a value may start at byte `i`: the start, or after a character `word` refuses.
fn starts_word(s: &str, i: usize, word: impl Fn(char) -> bool) -> bool {
    s.is_char_boundary(i) && s[..i].chars().next_back().is_none_or(|prev| !word(prev))
}

/// Every `literal` replaced by `with`, never inside a placeholder: anywhere when it is
/// [`ANYWHERE_CHARS`] characters or more, else as a whole word.
fn replace_literal(s: &str, literal: &str, with: &str) -> String {
    let (Some(first), Some(last)) = (literal.chars().next(), literal.chars().next_back()) else {
        return s.to_string();
    };
    let anywhere = literal.chars().count() >= ANYWHERE_CHARS;
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if let Some(p) = PLACEHOLDERS.iter().find(|p| s[i..].starts_with(**p)) {
            out.push_str(p);
            i += p.len();
            continue;
        }
        let c = s[i..].chars().next().unwrap_or_default();
        let first_ok = if matches!(first, '\\' | '/') {
            matches!(c, '\\' | '/')
        } else {
            c.to_lowercase().eq(first.to_lowercase())
        };
        if first_ok
            && (anywhere || !word_char(first) || starts_word(s, i, word_char))
            && let Some(end) = match_literal(s, i, literal)
            && (anywhere || !word_char(last) || !s[end..].chars().next().is_some_and(word_char))
        {
            out.push_str(with);
            i = end;
            continue;
        }
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// The path literal `name` as it is matched: without a `\\?\` prefix (`\\?\UNC\` becoming the
/// `\\` it stands for) and without separators at its end.
fn path_literal(name: &str) -> String {
    const UNC: &str = r"\\?\UNC\";
    let name = match name.get(..UNC.len()) {
        Some(head) if head.eq_ignore_ascii_case(UNC) => format!(r"\\{}", &name[UNC.len()..]),
        _ => name.strip_prefix(r"\\?\").unwrap_or(name).to_string(),
    };
    name.trim_end_matches(['\\', '/']).to_string()
}

/// Whether `a` and `b` are the same text in any letter case.
fn same_text(a: &str, b: &str) -> bool {
    a.chars()
        .flat_map(char::to_lowercase)
        .eq(b.chars().flat_map(char::to_lowercase))
}

/// Every SID (`S-1-<n>-<n>…`, any case, starting a word) replaced by `<sid>`.
fn sids(s: &str) -> String {
    let b = s.as_bytes();
    let digits = |from: usize| {
        b[from.min(b.len())..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count()
    };
    let mut out = String::with_capacity(s.len());
    let (mut i, mut kept) = (0, 0);
    while i + 4 <= b.len() {
        if matches!(b[i], b'S' | b's')
            && b[i + 1] == b'-'
            && b[i + 2] == b'1'
            && starts_word(s, i, |c| c.is_ascii_alphanumeric())
        {
            let mut j = i + 3;
            let mut groups = 0;
            while b.get(j) == Some(&b'-') {
                let d = digits(j + 1);
                if d == 0 {
                    break;
                }
                j += 1 + d;
                groups += 1;
            }
            if groups >= 2 {
                out.push_str(&s[kept..i]);
                out.push_str(SID);
                i = j;
                kept = j;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&s[kept..]);
    out
}

fn alnum(c: u8) -> bool {
    c.is_ascii_alphanumeric()
}
fn alnum_under(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}
fn alnum_dash_under(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}
fn upper_digit(c: u8) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_digit()
}

fn run_of(b: &[u8], from: usize, ok: fn(u8) -> bool) -> usize {
    b[from.min(b.len())..]
        .iter()
        .take_while(|c| ok(**c))
        .count()
}

/// The end of a JWT-shaped token at the start of `b`: three base64url parts, the first 10 bytes
/// or more, the others 8 or more.
fn jwt_at(b: &[u8]) -> Option<usize> {
    let one = run_of(b, 0, alnum_dash_under);
    if one < 10 || b.get(one) != Some(&b'.') {
        return None;
    }
    let two = run_of(b, one + 1, alnum_dash_under);
    let at = one + 1 + two;
    if two < 8 || b.get(at) != Some(&b'.') {
        return None;
    }
    let three = run_of(b, at + 1, alnum_dash_under);
    (three >= 8).then_some(at + 1 + three)
}

/// Every well-known secret that starts a word replaced by `<redacted>`.
fn tokens(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let (mut i, mut kept) = (0, 0);
    while i < b.len() {
        if !matches!(b[i], b'g' | b'h' | b's' | b'A' | b'x' | b'e')
            || !starts_word(s, i, |c| c.is_ascii_alphanumeric() || c == '_')
        {
            i += 1;
            continue;
        }
        let mut end = TOKENS.iter().find_map(|(prefix, ok, min)| {
            let body = i + prefix.len();
            (b.get(i..body) == Some(prefix.as_bytes()))
                .then(|| run_of(b, body, *ok))
                .filter(|len| len >= min)
                .map(|len| body + len)
        });
        if end.is_none() && b[i..].starts_with(b"eyJ") {
            end = jwt_at(&b[i..]).map(|e| i + e);
        }
        match end {
            Some(end) => {
                out.push_str(&s[kept..i]);
                out.push_str(REDACTED);
                i = end;
                kept = end;
            }
            None => i += 1,
        }
    }
    out.push_str(&s[kept..]);
    out
}

/// Every e-mail address replaced by `<redacted>`.
fn emails(s: &str) -> String {
    let b = s.as_bytes();
    let local = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'%' | b'+' | b'-');
    let domain = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-');
    let mut out = String::with_capacity(s.len());
    let (mut i, mut kept) = (0, 0);
    while let Some(off) = b.get(i..).and_then(|r| r.iter().position(|c| *c == b'@')) {
        let at = i + off;
        i = at + 1;
        let mut start = at;
        while start > kept && local(b[start - 1]) {
            start -= 1;
        }
        if start >= at {
            continue;
        }
        let mut stop = at + 1;
        while stop < b.len() && domain(b[stop]) {
            stop += 1;
        }
        // The rightmost `.` with at least two letters after it, and a domain part before it.
        let mut end = None;
        let mut dot = stop;
        while dot > at + 2 {
            dot -= 1;
            if b[dot] == b'.' {
                let letters = b[dot + 1..stop]
                    .iter()
                    .take_while(|c| c.is_ascii_alphabetic())
                    .count();
                if letters >= 2 {
                    end = Some(dot + 1 + letters);
                    break;
                }
            }
        }
        if let Some(end) = end {
            out.push_str(&s[kept..start]);
            out.push_str(REDACTED);
            i = end;
            kept = end;
        }
    }
    out.push_str(&s[kept..]);
    out
}

/// Every value under a scrub-word key, after `=` or `:`, replaced by `<redacted>` (quoted, a
/// quoted one keeps its quotes).
fn keys(s: &str) -> String {
    let b = s.as_bytes();
    let key_byte = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.');
    let spaces = |mut k: usize| {
        while matches!(b.get(k), Some(b' ' | b'\t')) {
            k += 1;
        }
        k
    };
    let mut out = String::with_capacity(s.len());
    let (mut i, mut kept) = (0, 0);
    while i < b.len() {
        if !key_byte(b[i]) || !starts_word(s, i, |c| c.is_ascii() && key_byte(c as u8)) {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && key_byte(b[i]) {
            i += 1;
        }
        let key = &s[start..i];
        let upper = key.to_ascii_uppercase();
        if !SCRUB_WORDS.iter().any(|w| upper.contains(w)) || upper.ends_with(".RS") {
            continue;
        }
        let mut k = i;
        let quoted = matches!(b.get(k), Some(b'"' | b'\''));
        if quoted {
            k += 1;
        }
        k = spaces(k);
        let separator = match b.get(k) {
            Some(b'=') => true,
            Some(b':') => b.get(k + 1) != Some(&b':') && (k == 0 || b[k - 1] != b':'),
            _ => false,
        };
        if !separator {
            continue;
        }
        let v = spaces(k + 1);
        let (end, with) = match b.get(v) {
            Some(&open @ (b'"' | b'\'')) => {
                let mut j = v + 1;
                while j < b.len() && b[j] != open {
                    j += if open == b'"' && b[j] == b'\\' { 2 } else { 1 };
                }
                let close = j.min(b.len());
                if s.get(v + 1..close) == Some(REDACTED) {
                    continue;
                }
                let q = char::from(open);
                ((close + 1).min(b.len()), format!("{q}{REDACTED}{q}"))
            }
            Some(_) => {
                let stop = |c: u8| {
                    c.is_ascii_whitespace()
                        || matches!(
                            c,
                            b',' | b';' | b'}' | b']' | b')' | b'"' | b'\'' | b'&' | b'<' | b'>'
                        )
                };
                let end = v + b[v..].iter().take_while(|c| !stop(**c)).count();
                if end == v || &s[v..end] == REDACTED {
                    continue;
                }
                (end, REDACTED.to_string())
            }
            None => continue,
        };
        out.push_str(&s[kept..v]);
        out.push_str(&with);
        i = end;
        kept = end;
    }
    out.push_str(&s[kept..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The vectors the bundle's redactor checks too (`lil-core`'s `redact`).
    const VECTORS: &str = include_str!("../tests/data/scrub-vectors.json");

    fn vectors() -> (Scrubber, Vec<(String, String)>) {
        let v: Value = serde_json::from_str(VECTORS).unwrap();
        let list = |key: &str| -> Vec<String> {
            v[key]
                .as_array()
                .unwrap()
                .iter()
                .map(|n| n.as_str().unwrap().to_string())
                .collect()
        };
        let names = list("machine_names");
        let terms = Terms {
            labels: list("labels"),
            profile_dir: v["profile_dir"].as_str().map(str::to_string),
            machine: names.first().cloned(),
            machine_names: names[1..].to_vec(),
            names: list("names"),
        };
        let scrub = Scrubber::new(&terms, None);
        let cases = v["cases"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    c[0].as_str().unwrap().to_string(),
                    c[1].as_str().unwrap().to_string(),
                )
            })
            .collect();
        (scrub, cases)
    }

    #[test] // spec: ARCH-121
    fn scrub_matches_the_shared_vectors() {
        let (scrub, cases) = vectors();
        assert!(cases.len() >= 20, "{}", cases.len());
        for (input, want) in cases {
            assert_eq!(scrub.text(&input), want, "{input:?}");
        }
    }

    #[test] // spec: ARCH-121
    fn scrub_reaches_every_string_of_a_value() {
        let (scrub, _) = vectors();
        let mut v = serde_json::json!({
            "text": r"C:\Users\Fake\Pictures",
            "rows": [{"msg": "mail someone@example.invalid"}, 3, true, null],
            r"C:\Users\Fake": "a key",
        });
        scrub.value(&mut v);
        assert_eq!(
            v,
            serde_json::json!({
                "text": r"%USERPROFILE%\Pictures",
                "rows": [{"msg": "mail <redacted>"}, 3, true, null],
                "%USERPROFILE%": "a key",
            })
        );
    }
}
