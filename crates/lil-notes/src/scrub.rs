//! ARCH-121's substitution for what a note captures from the app (QA-093): every string read
//! from the app (visible and selected text, `props` strings, labels, the context, event-log and
//! diagnostics rows, app-log lines) goes through [`Scrubber::text`] before it reaches
//! `note.json` or `note.md`. The owner's own note text and replies are never scrubbed.
//!
//! It is the diagnostics bundle's redaction (`lil-core`'s `redact`, Appendix G), which `lil_qt`
//! can't call (it doesn't depend on `lil-core`), ported as it is but for the bundle's reading of
//! `suite.toml`: the caller gives the Claude Code profile labels and folders ([`Terms`]).
//! `tests/data/scrub-vectors.json` holds cases that both this and the bundle's redactor must
//! turn into the same text, so the two can't drift.
//!
//! [`Scrubber::text`] runs these rules over every string, in order, and then again until
//! nothing changes, at most [`MAX_PASSES`] times, so a value encoded inside another encoding
//! goes too; each replacement counts once. It does so over the text as it came, then, when
//! the text holds terminal control sequences, strips them and does so again (below), so the
//! strip never undoes what the first round caught.
//!
//! 0. **Decoding.** One level of encoding is decoded: `%5C`, `%2F`, `%3A`, `%40`, `%20`,
//!    `%2B`, `%3D` and `%25`, percent-encoded UTF-8, and the `\uXXXX` (after any run of `\`),
//!    `&#NN;` and `&#xHH;` forms of those characters and of non-ASCII ones (a backslash stays
//!    escaped as `\\`), so an encoded path, name or address is seen.
//! 1. **Names**: every Claude Code profile label and profile folder (`config_dir`) of
//!    the caller gives ([`Terms`]), and any other name given, as written or JSON-escaped: `<redacted>`.
//!    A folder on a local drive goes with each part of its path in its long form or its 8.3 short
//!    form, whichever is given; Windows isn't asked about one on a network or missing drive,
//!    matched as given (under the user-profile folder, after either form of that one).
//! 2. **The user-profile folder**: `%USERPROFILE%`, in its long form and its 8.3 short form,
//!    whichever of them the environment gives, in any letter case, with any run of `\` or `/`
//!    as a separator (so escaped once or twice), with or without a `\\?\` prefix (owner
//!    decision 2026-10-22).
//! 3. **SIDs** (`S-1-<n>-<n>…`, any case), whatever follows them: `<sid>`.
//! 4. **`<scheme>:open/<payload>`** under a suite scheme (also `lil://open/`, and with `/`
//!    escaped), whether the payload decodes or not: `open/<redacted>`.
//! 5. **Deny URL tokens** (`deny/<confirmation id>/<token>`, each `/` escaped or not): the
//!    token.
//! 6. **Well-known secret formats**, with no key before them: GitHub tokens (`gh[pousr]_…`,
//!    `github_pat_…`), Hugging Face (`hf_…`), Anthropic and OpenAI keys (`sk-ant-…`, `sk-…`),
//!    age secret keys (`AGE-SECRET-KEY-1…`), Slack (`xox[abpr]-…`), AWS key ids (`AKIA…`),
//!    Google API keys (`AIza…`, `AQ.…`) and
//!    JWT-shaped tokens (`eyJ….….…`): where a word starts, and glued to a word too
//!    (`j_sk-ant-…`; Checkpoint A walkthrough) with a body of [`GLUED_BODY`] or more that
//!    looks like a secret ([`looks_secret`]; a JWT needs only the length). Each body is read
//!    once, so the work grows linearly with the text. A token's placeholder also takes the rest
//!    of the token one splitter cut off ([`tail_end`], PR #53 audit): a run of
//!    [`TAIL_CHARS`] or more of `A-Z a-z 0-9 _ -` across exactly one control character (CR LF
//!    as one), its written escape, a terminal control sequence (raw or written, or where one
//!    was removed), an invisible character or U+FFFE or U+FFFF (two of these in a row as
//!    one), and any SGR leftover `[…m` between them ([`cut_end`]). Only a token's placeholder
//!    does, as the token is matched, so no other rule's value is touched. A prefix whose body
//!    such a cut ends too soon is read on across it, and goes with the body's characters after
//!    it when the two parts together are long enough (PR #53 re-audit).
//! 7. **Credential Manager targets**: [`names::APP_NAME`] or [`names::LEGACY_APP_NAME`], an
//!    optional `-<channel>`, then `/<name>`, in any letter case; a quoted target to its quote.
//! 8. **E-mail addresses** (`[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}`).
//! 9. **The account name** (the profile folder's last part, in its long form and its 8.3 short
//!    form, whichever the environment gives, 4 characters or more): `<user>`.
//! 10. **The computer name** (its NetBIOS and DNS names, and their machine-id spellings):
//!     `<machine>`.
//! 11. **Values under scrub-word keys** ([`SCRUB_WORDS`], upper-cased). A key is a run of
//!     letters, digits, `_`, `-` and `.`, optionally quoted (with any escaping), followed by
//!     `=` or `:` (never `::`, a Rust path, and never a `.rs` file's line number). Its value is
//!     the quoted string (with any escaping), a TOML multi-line string (`'''…'''` or
//!     `"""…"""`, escaped any number of times) to its closer or, never closed, to the end of
//!     its line, the bracketed JSON, a `Debug` call such as `Some("…")` or `Secret("…")` to its
//!     closing parenthesis, or the word after it (two words after `Bearer`, `Basic`, `Digest`
//!     or `Token`). A flag holding a scrub word (`--api-key`) takes the next argument as its
//!     value, space-separated or the next element of an array; a `Debug` or tuple pair whose
//!     quoted first element holds a scrub word (`("API_KEY", "…")`) its quoted second element
//!     (Checkpoint A ruling).
//!
//! **Terminal control sequences** ([`strip_terminal`]): a CSI (`ESC [`, parameter and
//! intermediate bytes, a final byte, or up to a placeholder the first round left), an OSC
//! (`ESC ]` to its terminator: after a raw `ESC` a raw BEL or `ESC \`, after a written one
//! `\u0007`, `\x07` or a written `ESC \` of the same escape level, never `\a`) and, after a
//! raw `ESC`, a 2-byte sequence ([`LONE_FINALS`]; before any other byte the `ESC` goes alone).
//! The `ESC` is the raw byte or `\u001b`, `\x1b` or `\u{1b}` after any run of `\`; `\e`,
//! `\033`, `%1B` and `&#27;` are one only before a whole CSI. Nothing is put in their place,
//! so a value they split is whole again; where one stood is a word boundary.
//!
//! The known literals of rules 1, 2, 9 and 10 match in any letter case, a run of `\` or `/`
//! matching any such run (a `config_dir` without a trailing separator or a `\\?\` prefix); one
//! of [`ANYWHERE_CHARS`] characters or more goes wherever it is, inside a word too, and a
//! shorter one only as a whole word. No literal is matched inside a placeholder. Whether a
//! value starts a word is one test for every rule ([`starts_word`]), which counts an escape

use lil_platform::fs::drive_kind;
use lil_platform::names;
use lil_platform::path_text::{
    KnownFolders, Profile, ProfileForm, folder_at, long_name, separator_at, short_name,
};
use serde_json::Value;

/// How many decode-and-redact passes [`Scrubber::text`] makes at most.
pub const MAX_PASSES: usize = 3;
pub use lil_platform::path_text::ANYWHERE_CHARS;
/// The longest OSC body (`ESC ]` … BEL or `ESC \`) that is looked through for its end.
const MAX_OSC_BYTES: usize = 4096;
/// What a redacted value becomes.
pub const REDACTED: &str = "<redacted>";
pub use lil_platform::path_text::PROFILE;
/// What the computer name becomes.
pub const MACHINE: &str = "<machine>";
/// What a Windows SID becomes.
pub const SID: &str = "<sid>";
/// What the account name becomes.
pub const USER: &str = "<user>";
/// The placeholders, which no literal is ever matched inside.
const PLACEHOLDERS: [&str; 5] = [PROFILE, REDACTED, USER, MACHINE, SID];
/// Appendix F's scrub words: a key holding one (upper-cased) has its value redacted.
pub const SCRUB_WORDS: [&str; 7] = [
    "KEY",
    "TOKEN",
    "SECRET",
    "PASSWORD",
    "PASSWD",
    "CREDENTIAL",
    "AUTH",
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

impl Terms {
    /// The forms to look for, worked out once, with a folder's long name from `long` and its 8.3
    /// short name from `short` ([`KnownFolders::with_forms`]).
    fn compile_with(
        &self,
        long: impl Fn(&str) -> Option<String>,
        short: impl Fn(&str) -> Option<String>,
    ) -> Compiled {
        let KnownFolders {
            profile,
            users,
            names,
            folders,
        } = KnownFolders::with_forms(
            self.profile_dir.as_deref(),
            &self.names,
            long,
            short,
            drive_kind,
        );
        let mut words: Vec<String> = Vec::new();
        for name in self.labels.iter().cloned().chain(names) {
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
        let mut machines: Vec<String> = Vec::new();
        for name in self
            .machine
            .iter()
            .chain(&self.machine_names)
            .filter(|m| !m.is_empty())
        {
            for form in [name.to_lowercase(), lil_platform::machine_id_from(name)] {
                if !machines.contains(&form) {
                    machines.push(form);
                }
            }
        }
        machines.sort_by_key(|m| std::cmp::Reverse(m.len()));
        Compiled {
            profile,
            folders,
            words,
            users,
            machines,
        }
    }
}

/// Whether `a` and `b` are the same text in any letter case.
fn same_text(a: &str, b: &str) -> bool {
    a.chars()
        .flat_map(char::to_lowercase)
        .eq(b.chars().flat_map(char::to_lowercase))
}

/// [`Terms`] with their forms worked out, for scrubbing many strings.
#[derive(Debug, Clone)]
pub(crate) struct Compiled {
    profile: Profile,
    /// The names that are a full path, in every spelling.
    folders: Vec<ProfileForm>,
    /// The labels and other names, as written and JSON-escaped, longest first.
    words: Vec<String>,
    /// The account name (the profile folder's last part), in every form.
    users: Vec<String>,
    machines: Vec<String>,
}

/// What one [`Compiled::text`] call carries from rule to rule: how many replacements were made,
/// and where a stripped terminal control sequence stood (byte offsets, ascending, moved with
/// every rule's edits). Each of those places is a word boundary ([`starts_word`]).
#[derive(Debug, Default)]
struct Cx {
    n: u32,
    bounds: Vec<usize>,
}

impl Cx {
    /// Whether a stripped sequence stood at byte `i`.
    fn bound_at(&self, i: usize) -> bool {
        !self.bounds.is_empty() && self.bounds.binary_search(&i).is_ok()
    }
}

/// A rule's output, built from its input `s`: the text it keeps and its replacements, in
/// order. [`Out::finish`] moves [`Cx::bounds`] with the edits; a boundary inside a replaced
/// value goes with it.
struct Out<'a> {
    s: &'a str,
    out: String,
    last: usize,
    edits: Vec<(usize, usize, usize)>,
}

impl<'a> Out<'a> {
    fn new(s: &'a str) -> Self {
        Out {
            s,
            out: String::with_capacity(s.len()),
            last: 0,
            edits: Vec::new(),
        }
    }

    /// `s[start..end]` (at or after the previous replacement's end) becomes `with`.
    fn replace(&mut self, start: usize, end: usize, with: &str) {
        self.out.push_str(&self.s[self.last..start]);
        self.out.push_str(with);
        self.edits.push((start, end, with.len()));
        self.last = end;
    }

    fn finish(mut self, cx: &mut Cx) -> String {
        self.out.push_str(&self.s[self.last..]);
        if !self.edits.is_empty() && !cx.bounds.is_empty() {
            let edits = &self.edits;
            cx.bounds.retain_mut(|p| {
                let mut shift = 0isize;
                for &(start, end, len) in edits {
                    if *p <= start {
                        break;
                    }
                    if *p < end {
                        return false;
                    }
                    shift += len as isize - (end - start) as isize;
                }
                *p = p.saturating_add_signed(shift);
                true
            });
        }
        self.out
    }
}

impl Compiled {
    /// [`Scrubber::text`] (module docs): the rules over the text as it came; then, when it holds
    /// terminal control sequences, the rules again over it with them stripped (where each
    /// stood is a word boundary), so stripping never undoes what the first round caught.
    pub(crate) fn text(&self, s: &str) -> (String, u32) {
        let mut cx = Cx::default();
        let first = self.passes(s, &mut cx);
        let Some((stripped, bounds)) = strip_terminal(&first) else {
            return (first, cx.n);
        };
        cx.bounds = bounds;
        let second = self.passes(&stripped, &mut cx);
        (second, cx.n)
    }

    /// The decode-and-redact pass, again until nothing changes, at most [`MAX_PASSES`] times,
    /// so an encoding nested in another (each pass decodes one level) is redacted too.
    fn passes(&self, s: &str, cx: &mut Cx) -> String {
        let mut current = self.pass(s, cx);
        for _ in 1..MAX_PASSES {
            let next = self.pass(&current, cx);
            if next == current {
                break;
            }
            current = next;
        }
        current
    }

    /// One decode-and-redact pass over `s` (module docs).
    fn pass(&self, s: &str, cx: &mut Cx) -> String {
        let s = decode_escapes(s, cx);
        let folder_at = |s: &str, i: usize| folder_at(&self.folders, s, i);
        let mut s = replace_folders(&s, folder_at, REDACTED, cx);
        for word in &self.words {
            s = replace_literal(&s, word, REDACTED, cx);
        }
        let s = self.profile(&s, cx);
        let s = sids(&s, cx);
        let s = open_payloads(&s, cx);
        let s = deny_tokens(&s, cx);
        let s = known_tokens(&s, cx);
        let s = targets(&s, cx);
        let mut s = emails(&s, cx);
        for user in &self.users {
            s = replace_literal(&s, user, USER, cx);
        }
        for form in &self.machines {
            s = replace_literal(&s, form, MACHINE, cx);
        }
        keys(&s, cx)
    }
    fn profile(&self, s: &str, cx: &mut Cx) -> String {
        if self.profile.is_empty() {
            return s.to_string();
        }
        replace_folders(s, |s, i| self.profile.match_at(s, i), PROFILE, cx)
    }
}
/// How an `ESC` was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EscForm {
    /// The raw byte.
    Raw,
    /// `\u001b`, `\x1b` or `\u{1b}` after a run of this many `\`: what JSON, Python's `repr`
    /// and Rust's `Debug` write.
    Written(usize),
    /// `\e` or `\033` (after a run of `\`), `%1B` or `&#27;`: spellings of source text, an
    /// `ESC` only before a whole CSI.
    Source,
}

/// An `ESC` found at some byte: where it ends, how many backslashes of the run before it stay
/// (the escapes of other levels, as [`decode_escapes`] keeps them), and how it was written.
#[derive(Debug, Clone, Copy)]
struct Esc {
    end: usize,
    keep: usize,
    form: EscForm,
}

/// One text, with the length of the run of `\` that starts at each of its bytes, from a single
/// backward pass, so no scan counts a run again at every byte of it (Checkpoint A ruling: a key
/// before a long run of `\` took quadratic time). The table borrows the text it was built from,
/// and the helpers read both from it, so a table can never index another text (review fix M-7).
/// Each scan over a text builds one for that text.
struct Runs<'a> {
    text: &'a str,
    from: Vec<u32>,
}

impl<'a> Runs<'a> {
    fn new(text: &'a str) -> Runs<'a> {
        let b = text.as_bytes();
        let mut from = vec![0u32; b.len() + 1];
        for i in (0..b.len()).rev() {
            if b[i] == b'\\' {
                from[i] = from[i + 1].saturating_add(1);
            }
        }
        Runs { text, from }
    }

    /// The text's bytes.
    fn bytes(&self) -> &'a [u8] {
        self.text.as_bytes()
    }

    /// The run of `\` starting at byte `i`; 0 at or past the text's end.
    fn at(&self, i: usize) -> usize {
        self.from.get(i).map_or(0, |n| *n as usize)
    }
}

/// The `ESC` at byte `i` of `runs`' text, in any spelling of [`EscForm`].
fn esc_at(runs: &Runs<'_>, i: usize) -> Option<Esc> {
    let b = runs.bytes();
    let source = |end: usize| Esc {
        end,
        keep: 0,
        form: EscForm::Source,
    };
    match *b.get(i)? {
        0x1b => {
            return Some(Esc {
                end: i + 1,
                keep: 0,
                form: EscForm::Raw,
            });
        }
        b'%' => {
            return b
                .get(i + 1..i + 3)
                .filter(|h| h.eq_ignore_ascii_case(b"1b"))
                .map(|_| source(i + 3));
        }
        b'&' => return b[i..].starts_with(b"&#27;").then(|| source(i + 5)),
        b'\\' => {}
        _ => return None,
    }
    let run = runs.at(i);
    let rest = &b[i + run..];
    let (body, form) =
        if rest.len() >= 5 && rest[0] == b'u' && rest[1..5].eq_ignore_ascii_case(b"001b") {
            (5, EscForm::Written(run))
        } else if rest.len() >= 3 && rest[0] == b'x' && rest[1..3].eq_ignore_ascii_case(b"1b") {
            (3, EscForm::Written(run))
        } else if rest.starts_with(b"u{") {
            let digits = rest[2..]
                .iter()
                .take_while(|c| c.is_ascii_hexdigit())
                .count();
            let hex = std::str::from_utf8(&rest[2..2 + digits]).unwrap_or_default();
            let ok = digits > 0
                && rest.get(2 + digits) == Some(&b'}')
                && u32::from_str_radix(hex, 16) == Ok(0x1b);
            (ok.then_some(3 + digits)?, EscForm::Written(run))
        } else if rest.starts_with(b"033") {
            (3, EscForm::Source)
        } else if rest.first() == Some(&b'e') {
            (1, EscForm::Source)
        } else {
            return None;
        };
    let keep = if run % 2 == 1 { run - 1 } else { run - 2 };
    Some(Esc {
        end: i + run + body,
        keep,
        form,
    })
}

/// The end of a string terminator `ESC \` at byte `j` that closes an OSC opened by an `ESC`
/// written `form`: after a raw `ESC`, a raw one and one `\`; after a written one, a written
/// one of the same escape level (backslash parity) and a `\` written as `\\`.
fn st_at(runs: &Runs<'_>, j: usize, form: EscForm) -> Option<usize> {
    let esc = esc_at(runs, j)?;
    let run = runs.at(esc.end);
    match (form, esc.form) {
        (EscForm::Raw, EscForm::Raw) => (run >= 1).then_some(esc.end + 1),
        (EscForm::Written(r), EscForm::Written(r2)) if r % 2 == r2 % 2 => {
            let take = run - run % 2;
            (take > 0).then_some(esc.end + take)
        }
        _ => None,
    }
}

/// The end of the terminator at byte `j` of an OSC opened by an `ESC` written `form`: after a
/// raw `ESC`, the raw BEL or a raw `ESC \`; after a written one, `\u0007` or `\x07` at the
/// `ESC`'s own escape level (backslash parity), or a written `ESC \` ([`st_at`]). `\a` is never
/// a BEL: in log text it is a backslash and a letter, as in `D:\assets`.
fn osc_end_at(runs: &Runs<'_>, j: usize, form: EscForm) -> Option<usize> {
    let b = runs.bytes();
    match form {
        EscForm::Raw if b.get(j) == Some(&0x07) => return Some(j + 1),
        EscForm::Written(r) => {
            let run = runs.at(j);
            let rest = &b[j + run..];
            if run > 0 && run % 2 == r % 2 {
                if rest.starts_with(b"u0007") {
                    return Some(j + run + 5);
                }
                if rest.starts_with(b"x07") {
                    return Some(j + run + 3);
                }
            }
        }
        _ => {}
    }
    st_at(runs, j, form)
}

/// The end of a whole CSI whose `[` is just before byte `j`: parameter bytes, intermediate
/// bytes and a final byte (0x40–0x7E). A `"` or a `\` never belongs to one, so JSON stays JSON,
/// and neither does a placeholder: a CSI whose tail a first-round redaction replaced ends where
/// the placeholder starts.
fn csi_end(s: &str, j: usize) -> Option<usize> {
    let b = s.as_bytes();
    let placeholder = |j: usize| PLACEHOLDERS.iter().any(|p| s[j..].starts_with(p));
    let mut j = j;
    while j < b.len() && (0x30..=0x3f).contains(&b[j]) && !placeholder(j) {
        j += 1;
    }
    while j < b.len() && (0x20..=0x2f).contains(&b[j]) && b[j] != b'"' && !placeholder(j) {
        j += 1;
    }
    if j < b.len() && placeholder(j) {
        return Some(j);
    }
    (j < b.len() && (0x40..=0x7e).contains(&b[j]) && b[j] != b'\\').then_some(j + 1)
}

/// The final bytes of the 2-byte sequences a raw `ESC` starts (`ESC 7`, `ESC c`, `ESC \` …).
const LONE_FINALS: &[u8] = b"78=>cDEHMNOPZ\\";

/// The end of the terminal control sequence started by `esc` in `s`, if it starts one: a CSI
/// for every spelling; an OSC to its terminator ([`osc_end_at`]) for a raw or written `ESC`;
/// for a raw `ESC`, one of [`LONE_FINALS`] after it, or else the `ESC` alone. A written or
/// source `ESC` that starts none of these is no `ESC`.
fn sequence_end(runs: &Runs<'_>, esc: &Esc) -> Option<usize> {
    let (s, b) = (runs.text, runs.bytes());
    let p = esc.end;
    let raw = esc.form == EscForm::Raw;
    match b.get(p) {
        Some(b'[') => csi_end(s, p + 1).or(raw.then_some(p)),
        Some(b']') if esc.form != EscForm::Source => {
            let mut j = p + 1;
            while j < b.len() && j - p <= MAX_OSC_BYTES && !matches!(b[j], b'"' | b'\n') {
                if let Some(end) = osc_end_at(runs, j, esc.form) {
                    return Some(end);
                }
                // A run of `\` is one escape level: never looked into from its middle.
                j += runs.at(j).max(1);
            }
            raw.then_some(p)
        }
        Some(c) if raw && LONE_FINALS.contains(c) => Some(p + 1),
        _ => raw.then_some(p),
    }
}

/// The end of a plain SGR at byte `j` of `s`, if one starts there: an `ESC` in any spelling
/// ([`esc_at`]), `[`, parameters from `0-9 ; :` only, no intermediate bytes, then `m`. It is
/// the only sequence a first-round word steps over (never an `ESC \`, an OSC or any other
/// CSI), and it is looked for only at a byte that can start an `ESC` spelling, so a run of
/// `\` is counted once.
fn plain_sgr_at(runs: &Runs<'_>, j: usize) -> Option<usize> {
    let b = runs.bytes();
    let starts = match *b.get(j)? {
        0x1b | b'%' | b'&' => true,
        b'\\' => j == 0 || b[j - 1] != b'\\',
        _ => false,
    };
    if !starts {
        return None;
    }
    let esc = esc_at(runs, j)?;
    if b.get(esc.end) != Some(&b'[') {
        return None;
    }
    let params = b[esc.end + 1..]
        .iter()
        .take_while(|c| c.is_ascii_digit() || matches!(c, b';' | b':'))
        .count();
    let m = esc.end + 1 + params;
    (b.get(m) == Some(&b'm')).then_some(m + 1)
}

/// `s` with every terminal control sequence removed (module docs, rule 0), and where each run
/// of them stood (byte offsets in the result, ascending); `None` when it has none. Nothing is
/// put in their place, so a value a sequence split is whole again.
fn strip_terminal(s: &str) -> Option<(String, Vec<usize>)> {
    let maybe = ["\u{1b}", "1b", "1B", "\\e", "\\033", "&#27;"];
    if !maybe.iter().any(|m| s.contains(m)) {
        return None;
    }
    let b = s.as_bytes();
    let runs = Runs::new(s);
    let mut out = String::with_capacity(s.len());
    let mut bounds: Vec<usize> = Vec::new();
    let (mut last, mut i) = (0, 0);
    while i < b.len() {
        let Some((esc, mut end)) =
            esc_at(&runs, i).and_then(|esc| sequence_end(&runs, &esc).map(|end| (esc, end)))
        else {
            // A run of `\` is one escape level: never looked into from its middle.
            i += runs.at(i).max(1);
            continue;
        };
        out.push_str(&s[last..i + esc.keep]);
        // The sequences right after it go with it.
        while let Some(next) = esc_at(&runs, end).filter(|e| e.keep == 0)
            && let Some(next_end) = sequence_end(&runs, &next)
        {
            end = next_end;
        }
        if bounds.last() != Some(&out.len()) {
            bounds.push(out.len());
        }
        last = end;
        i = end;
    }
    if last == 0 {
        return None;
    }
    out.push_str(&s[last..]);
    Some((out, bounds))
}

/// `s` with one level of the encodings of rule 0 decoded (module docs); borrowed when there are
/// none. `%25` decodes to `%`, so a twice percent-encoded form is decoded by the next pass; a
/// run of percent-encoded bytes that is UTF-8 decodes to its characters; a `\uXXXX` escape
/// after any run of `\` (a JSON string inside a JSON string) decodes, the run losing the
/// backslashes of that escape level; and `&#NN;` / `&#xHH;` decode as the `\u` forms do.
fn decode_escapes(s: &str, cx: &mut Cx) -> String {
    if !s.contains('%') && !s.contains("\\u") && !s.contains("&#") {
        return s.to_string();
    }
    let b = s.as_bytes();
    let hex = |range: std::ops::Range<usize>| {
        b.get(range.clone())
            .filter(|h| h.iter().all(u8::is_ascii_hexdigit))
            .and_then(|_| u32::from_str_radix(&s[range], 16).ok())
    };
    // What a code point decodes to, if it is one rule 0 decodes.
    let decoded = |code: u32| match code {
        0x5c => Some(r"\\".to_string()),
        0x2f | 0x3a | 0x40 | 0x20 | 0x2b | 0x3d => char::from_u32(code).map(String::from),
        0xa0.. => char::from_u32(code).map(String::from),
        _ => None,
    };
    let mut out = Out::new(s);
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(code) = hex(i + 1..i + 3)
        {
            if code == 0x25 {
                out.replace(i, i + 3, "%");
                i += 3;
                continue;
            }
            if code >= 0x80 {
                // A run of percent-encoded bytes: decoded when it is UTF-8.
                let mut bytes = Vec::new();
                let mut j = i;
                while b.get(j) == Some(&b'%')
                    && let Some(byte) = hex(j + 1..j + 3).filter(|c| *c >= 0x80)
                {
                    bytes.push(byte as u8);
                    j += 3;
                }
                if let Ok(text) = String::from_utf8(bytes) {
                    out.replace(i, j, &text);
                    i = j;
                    continue;
                }
            } else if let Some(text) = decoded(code) {
                // `%5C` becomes an escaped backslash, so JSON stays JSON.
                out.replace(i, i + 3, &text);
                i += 3;
                continue;
            }
        }
        if b[i] == b'\\' {
            let run = b[i..].iter().take_while(|c| **c == b'\\').count();
            let u = i + run;
            if b.get(u) == Some(&b'u')
                && let Some(text) = hex(u + 1..u + 5).and_then(decoded)
            {
                // The escape's own backslashes go: one at its level, the others pairs.
                let keep = if run % 2 == 1 { run - 1 } else { run - 2 };
                out.replace(i, u + 5, &format!("{}{text}", &s[i..i + keep]));
                i = u + 5;
                continue;
            }
            i += run;
            continue;
        }
        if b[i] == b'&' && b.get(i + 1) == Some(&b'#') {
            let (digits, radix, from) = match b.get(i + 2) {
                Some(b'x' | b'X') => (
                    b[i + 3..]
                        .iter()
                        .take_while(|c| c.is_ascii_hexdigit())
                        .count(),
                    16,
                    i + 3,
                ),
                _ => (
                    b[i + 2..].iter().take_while(|c| c.is_ascii_digit()).count(),
                    10,
                    i + 2,
                ),
            };
            if (1..=6).contains(&digits)
                && b.get(from + digits) == Some(&b';')
                && let Some(text) = u32::from_str_radix(&s[from..from + digits], radix)
                    .ok()
                    .and_then(decoded)
            {
                out.replace(i, from + digits + 1, &text);
                i = from + digits + 1;
                continue;
            }
        }
        i += 1;
    }
    out.finish(cx)
}

/// A letter, a digit or `_`: what a whole word can't touch.
fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether a value may start at byte `i` of `s`, the one "not inside a word" test every rule
/// uses: at the text's start, after a character that isn't a word character (as `word`
/// says), or right after an escape: `\n`, `\r`, `\t`, `\b`, `\f`, `\v`, `\a`, `\e` or `\0`,
/// `\xXX`, `\uXXXX` or `\UXXXXXXXX` (after any run of `\`), or `%XX`, decoded or not. An
/// escape is a boundary, so a value at the start of an escaped line is found too. So is the
/// place a stripped terminal control sequence stood ([`Cx::bounds`]), and the place a CSI's
/// final byte would go after an `ESC [` and its parameters, so a value a cut sequence runs into
/// is found before the strip. (`\"`, `\\`, `\/`, `\u{…}`, `&#NN;` and `&#xHH;` end in a
/// character that is no word character anyway.)
fn starts_word(s: &str, i: usize, word: impl Fn(char) -> bool, cx: &Cx) -> bool {
    if !s.is_char_boundary(i) {
        return false;
    }
    let Some(prev) = s[..i].chars().next_back() else {
        return true;
    };
    let b = s.as_bytes();
    !word(prev) || cx.bound_at(i) || after_escape(b, i) || after_csi_head(b, i)
}

/// Whether byte `i` of `b` comes after an `ESC [` (any spelling) and parameter bytes, where a
/// CSI's final byte would go.
fn after_csi_head(b: &[u8], i: usize) -> bool {
    let mut k = i;
    while k > 0 && (0x30..=0x3f).contains(&b[k - 1]) {
        k -= 1;
    }
    if k == i || k < 2 || b[k - 1] != b'[' {
        return false;
    }
    let e = k - 1;
    b[e - 1] == 0x1b
        || matches!(b[e - 1], b'}' | b';')
        || b[..e].ends_with(br"\033")
        || after_escape(b, e)
}

/// Whether byte `i` of `b` comes right after one of [`starts_word`]'s escapes.
fn after_escape(b: &[u8], i: usize) -> bool {
    let after_backslash = |at: usize| at > 0 && b[at - 1] == b'\\';
    // `letter` then `digits` hex digits, ending at `i`, after a `\`.
    let hex_escape = |letter: u8, digits: usize| {
        i > digits
            && b[i - digits - 1] == letter
            && b[i - digits..i].iter().all(u8::is_ascii_hexdigit)
            && after_backslash(i - digits - 1)
    };
    (i >= 2
        && matches!(
            b[i - 1],
            b'n' | b'r' | b't' | b'b' | b'f' | b'v' | b'a' | b'e' | b'0'
        )
        && after_backslash(i - 1))
        || hex_escape(b'x', 2)
        || hex_escape(b'u', 4)
        || hex_escape(b'U', 8)
        || (i >= 3 && b[i - 3] == b'%' && b[i - 2..i].iter().all(u8::is_ascii_hexdigit))
}

/// The end of the known literal `literal` in `s` from byte `j`, compared after normalising: in
/// any letter case, and with a run of `\` or `/` in it matching any run of `\` or `/`.
fn match_literal(s: &str, j: usize, literal: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut j = j;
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

/// Every folder that `folder_at` finds the end of, from the byte it starts at, replaced by `with`.
fn replace_folders(
    s: &str,
    folder_at: impl Fn(&str, usize) -> Option<usize>,
    with: &str,
    cx: &mut Cx,
) -> String {
    let mut out = Out::new(s);
    let mut i = 0;
    while i < s.len() {
        if let Some(end) = folder_at(s, i) {
            out.replace(i, end, with);
            cx.n += 1;
            i = end;
            continue;
        }
        i += 1;
    }
    out.finish(cx)
}

/// Every known literal `literal` ([`match_literal`]) replaced by `with`, never inside a
/// placeholder: wherever it is when it is [`ANYWHERE_CHARS`] characters or more, else as a
/// whole word (where it starts or ends with a letter, digit or `_`, it starts a word,
/// [`starts_word`], and the character after it isn't one).
fn replace_literal(s: &str, literal: &str, with: &str, cx: &mut Cx) -> String {
    let (Some(first), Some(final_char)) = (literal.chars().next(), literal.chars().next_back())
    else {
        return s.to_string();
    };
    let anywhere = literal.chars().count() >= ANYWHERE_CHARS;
    let b = s.as_bytes();
    let mut out = Out::new(s);
    let mut i = 0;
    while i < s.len() {
        if matches!(b[i], b'%' | b'<')
            && let Some(p) = PLACEHOLDERS.iter().find(|p| s[i..].starts_with(**p))
        {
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
            && (anywhere || !word_char(first) || starts_word(s, i, word_char, cx))
            && let Some(end) = match_literal(s, i, literal)
            && (anywhere
                || !word_char(final_char)
                || cx.bound_at(end)
                || !s[end..].chars().next().is_some_and(word_char))
        {
            out.replace(i, end, with);
            cx.n += 1;
            i = end;
            continue;
        }
        i += c.len_utf8();
    }
    out.finish(cx)
}

/// Whether `key` holds a scrub word (upper-cased).
fn holds_scrub_word(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    SCRUB_WORDS.iter().any(|w| upper.contains(w))
}

/// Every Windows SID (`S-1-<n>-<n>…`, any case, starting a word) replaced by `<sid>`, whatever
/// follows it; it ends at the first `-` not followed by a digit (`-dev`, `-test-…` stay).
fn sids(s: &str, cx: &mut Cx) -> String {
    let b = s.as_bytes();
    let digits = |from: usize| {
        b[from.min(b.len())..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count()
    };
    let mut out = Out::new(s);
    let mut i = 0;
    while i + 4 <= b.len() {
        let starts = matches!(b[i], b'S' | b's')
            && b[i + 1] == b'-'
            && b[i + 2] == b'1'
            && starts_word(s, i, |c| c.is_ascii_alphanumeric(), cx);
        if starts {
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
                out.replace(i, j, SID);
                cx.n += 1;
                i = j;
                continue;
            }
        }
        i += 1;
    }
    out.finish(cx)
}

/// Every `open/` payload under a suite scheme (`lil`, `lil-dev`, `lil-test-…`, any case,
/// starting a word) replaced, whether it decodes or not: it is a path, a ref or a name
/// (APP-020). The scheme may be followed by `//` (`lil://open/…`), and each `/` may be escaped
/// (`open\/…`); the payload runs over `[A-Za-z0-9+/=_-]`, standard base64 included.
fn open_payloads(s: &str, cx: &mut Cx) -> String {
    let b = s.as_bytes();
    let scheme_char = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    // A `/`, escaped with any run of `\` or not: its length.
    let slash = |at: usize| {
        let run = b[at.min(b.len())..]
            .iter()
            .take_while(|c| **c == b'\\')
            .count();
        (b.get(at + run) == Some(&b'/')).then_some(run + 1)
    };
    let payload_byte =
        |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'=' | b'_' | b'-');
    let mut out = Out::new(s);
    let mut i = 0;
    while i + 3 <= b.len() {
        if !(b[i..i + 3].eq_ignore_ascii_case(b"lil") && starts_word(s, i, scheme_char, cx)) {
            i += 1;
            continue;
        }
        let mut j = i + 3;
        if b.get(j) == Some(&b'-') {
            j += 1;
            while b
                .get(j)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'-' || *c == b'_')
            {
                j += 1;
            }
        }
        if b.get(j) != Some(&b':') {
            i += 1;
            continue;
        }
        j += 1;
        // `lil://open/…`
        for _ in 0..2 {
            if let Some(len) = slash(j) {
                j += len;
            }
        }
        let verb = b
            .get(j..j + 4)
            .is_some_and(|v| v.eq_ignore_ascii_case(b"open"));
        let Some(sep) = verb.then(|| slash(j + 4)).flatten() else {
            i += 1;
            continue;
        };
        let from = j + 4 + sep;
        let mut end = from;
        loop {
            if end < b.len() && payload_byte(b[end]) {
                end += 1;
            } else if let Some(len) = slash(end).filter(|_| b.get(end) == Some(&b'\\')) {
                // A standard-base64 `/` escaped in JSON.
                end += len;
            } else {
                break;
            }
        }
        if end == from {
            i = from;
            continue;
        }
        out.replace(from, end, REDACTED);
        cx.n += 1;
        i = end;
    }
    out.finish(cx)
}

/// `deny/cf_<16 hex>/<32 hex>` with its token replaced; each `/` may be escaped (`\/`, with any
/// run of `\`).
fn deny_tokens(s: &str, cx: &mut Cx) -> String {
    let b = s.as_bytes();
    let hex = |range: std::ops::Range<usize>| {
        b.get(range)
            .is_some_and(|r| r.iter().all(u8::is_ascii_hexdigit))
    };
    // A `/`, escaped with any run of `\` or not: its length.
    let slash = |at: usize| {
        let run = b[at.min(b.len())..]
            .iter()
            .take_while(|c| **c == b'\\')
            .count();
        (b.get(at + run) == Some(&b'/')).then_some(run + 1)
    };
    let mut out = Out::new(s);
    let mut i = 0;
    while i + 4 <= b.len() {
        let id = b[i..i + 4]
            .eq_ignore_ascii_case(b"deny")
            .then(|| slash(i + 4))
            .flatten()
            .map(|len| i + 4 + len)
            .filter(|cf| {
                b.get(*cf..cf + 3)
                    .is_some_and(|h| h.eq_ignore_ascii_case(b"cf_"))
            })
            .map(|cf| cf + 3);
        if let Some(id) = id
            && hex(id..id + 16)
            && let Some(len) = slash(id + 16)
        {
            let token = id + 16 + len;
            if hex(token..token + 32) {
                out.replace(token, token + 32, REDACTED);
                cx.n += 1;
                i = token + 32;
                continue;
            }
        }
        i += 1;
    }
    out.finish(cx)
}

/// A well-known secret format: its prefix, the bytes its body may hold, and the body's
/// shortest length.
struct TokenFormat {
    prefix: &'static str,
    body: fn(u8) -> bool,
    min: usize,
}

fn alnum(c: u8) -> bool {
    c.is_ascii_alphanumeric()
}

fn alnum_under(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

fn alnum_dash_under(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'-' || c == b'_'
}

fn upper_digit(c: u8) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_digit()
}

/// How many bytes of `b` from `from` `ok` holds.
fn body_run(b: &[u8], from: usize, ok: fn(u8) -> bool) -> usize {
    b[from.min(b.len())..]
        .iter()
        .take_while(|c| ok(**c))
        .count()
}

/// A byte a JWT-shaped token or an `AQ.` key may hold: base64url or a `.` between its parts.
fn alnum_dash_under_dot(c: u8) -> bool {
    alnum_dash_under(c) || c == b'.'
}

/// The end of the JWT-shaped token at the start of `b` (`eyJ`…): three base64url parts, the
/// first 10 bytes or more, the others 8 or more; else the first part's length.
fn jwt_at(b: &[u8]) -> Result<usize, usize> {
    let one = body_run(b, 0, alnum_dash_under);
    let two = (b.get(one) == Some(&b'.')).then(|| body_run(b, one + 1, alnum_dash_under));
    let three = two.filter(|t| *t >= 8).and_then(|t| {
        let at = one + 1 + t;
        (b.get(at) == Some(&b'.')).then(|| (at, body_run(b, at + 1, alnum_dash_under)))
    });
    match three {
        Some((at, len)) if one >= 10 && len >= 8 => Ok(at + 1 + len),
        _ => Err(one),
    }
}

/// Rule 6's formats (module docs); the longer prefix of two that overlap first.
const TOKEN_FORMATS: &[TokenFormat] = &[
    TokenFormat {
        prefix: "github_pat_",
        body: alnum_under,
        min: 20,
    },
    TokenFormat {
        prefix: "ghp_",
        body: alnum,
        min: 20,
    },
    TokenFormat {
        prefix: "gho_",
        body: alnum,
        min: 20,
    },
    TokenFormat {
        prefix: "ghu_",
        body: alnum,
        min: 20,
    },
    TokenFormat {
        prefix: "ghs_",
        body: alnum,
        min: 20,
    },
    TokenFormat {
        prefix: "ghr_",
        body: alnum,
        min: 20,
    },
    TokenFormat {
        prefix: "hf_",
        body: alnum,
        min: 20,
    },
    TokenFormat {
        prefix: "sk-ant-",
        body: alnum_dash_under,
        min: 16,
    },
    TokenFormat {
        prefix: "sk-",
        body: alnum_dash_under,
        min: 16,
    },
    TokenFormat {
        prefix: "AGE-SECRET-KEY-1",
        body: upper_digit,
        min: 50,
    },
    TokenFormat {
        prefix: "xoxa-",
        body: alnum_dash_under,
        min: 10,
    },
    TokenFormat {
        prefix: "xoxb-",
        body: alnum_dash_under,
        min: 10,
    },
    TokenFormat {
        prefix: "xoxp-",
        body: alnum_dash_under,
        min: 10,
    },
    TokenFormat {
        prefix: "xoxr-",
        body: alnum_dash_under,
        min: 10,
    },
    TokenFormat {
        prefix: "AKIA",
        body: upper_digit,
        min: 16,
    },
    TokenFormat {
        prefix: "AIza",
        body: alnum_dash_under,
        min: 35,
    },
    // Google's newer API keys. Google documents the key type but not its prefix or length:
    // `AQ.` comes from two user reports. The body may hold a further `.`, and 30 characters
    // leave a sentence's end, a number and a file name such as `AQ.report.txt` alone.
    TokenFormat {
        prefix: "AQ.",
        body: alnum_dash_under_dot,
        min: 30,
    },
];

/// The shortest body (after its prefix) of a well-known secret glued to a word, such as an
/// id's `j_` before it; it must also look like a secret ([`looks_secret`]). A shorter one
/// counts only where a word starts.
pub const GLUED_BODY: usize = 32;

/// Whether a body glued to a word looks like a secret rather than a name (CA-walk review):
/// at least two digits and two letters, and one part between `-`, `_` and `.` of 16 characters
/// or more holding both letters and digits. A hyphenated name (`task-generate-…-batch-01`) has
/// no such part. Whatever fails this, every suffix of it fails too.
fn looks_secret(body: &[u8]) -> bool {
    let digits = body.iter().filter(|c| c.is_ascii_digit()).count();
    let letters = body.iter().filter(|c| c.is_ascii_alphabetic()).count();
    digits >= 2
        && letters >= 2
        && body.split(|c| matches!(c, b'-' | b'_' | b'.')).any(|part| {
            part.len() >= 16
                && part.iter().any(u8::is_ascii_digit)
                && part.iter().any(u8::is_ascii_alphabetic)
        })
}

/// Every well-known secret (rule 6) replaced, wherever it is: at a word's start, or glued to a
/// word with a body of [`GLUED_BODY`] or more that looks like a secret. A body is read only at
/// its format's prefix, and once a long glued body fails, no later glued start inside it is
/// read again (its body is a suffix of the one that failed, so it fails too): the work is
/// linear in the text (CA-walk review). A body one splitter cuts before it is long enough
/// ([`cut_end`]) is read on across it, once per cut (PR #53 re-audit).
fn known_tokens(s: &str, cx: &mut Cx) -> String {
    let b = s.as_bytes();
    let run = |from: usize, ok: fn(u8) -> bool| body_run(b, from, ok);
    // The text's runs of `\`, read once and only when a token's rest is looked for.
    let mut runs: Option<Runs<'_>> = None;
    // Where each format's last long glued body that failed ends, and the JWT's.
    let mut dead = [0usize; TOKEN_FORMATS.len()];
    let mut jwt_dead = 0usize;
    // Where each format's last glued body read on across a cut, and the JWT's, was cut.
    let mut cut_dead = [usize::MAX; TOKEN_FORMATS.len()];
    let mut jwt_cut_dead = usize::MAX;
    let mut jwt_run_end = 0usize;
    let mut out = Out::new(s);
    let mut i = 0;
    while i < b.len() {
        let could_start = matches!(b[i], b'g' | b'h' | b's' | b'A' | b'x' | b'e');
        if !could_start {
            i += 1;
            continue;
        }
        let mut word_start: Option<bool> = None;
        let mut at_word = || {
            *word_start.get_or_insert_with(|| {
                starts_word(s, i, |c| c.is_ascii_alphanumeric() || c == '_', cx)
            })
        };
        let mut end = None;
        for (k, f) in TOKEN_FORMATS.iter().enumerate() {
            let p = f.prefix.as_bytes();
            let body = i + p.len();
            if b.get(i..body) != Some(p) {
                continue;
            }
            let word = at_word();
            if !word && body < dead[k] {
                continue;
            }
            let len = run(body, f.body);
            let least = if word { f.min } else { f.min.max(GLUED_BODY) };
            if len >= least {
                if word || looks_secret(&b[body..body + len]) {
                    end = Some(body + len);
                    break;
                }
                dead[k] = body + len;
            } else if word || body + len != cut_dead[k] {
                // Cut before it is long enough: the body read on across one splitter (PR #53
                // re-audit), the two parts together long enough.
                let cut = body + len;
                if let Some(q) = cut_at(s, cut, cx, &mut runs) {
                    let more = run(q, f.body);
                    let whole = len + more >= least
                        && (word || looks_secret(&[&b[body..cut], &b[q..q + more]].concat()));
                    if whole {
                        end = Some(q + more);
                        break;
                    }
                    if !word {
                        cut_dead[k] = cut;
                    }
                }
            }
        }
        // A JWT: three base64url parts, the first a JSON header (`eyJ`).
        if end.is_none() && b[i..].starts_with(b"eyJ") && i >= jwt_dead {
            let word = at_word();
            let long_enough = |e: usize| word || e - 3 >= GLUED_BODY;
            let found = jwt_at(&b[i..]);
            match found {
                Ok(e) if long_enough(e) => end = Some(i + e),
                _ => {
                    // Cut before its shortest form, or before it is long enough: read on
                    // across one splitter (PR #53 re-audit).
                    // A start inside the run of JWT bytes last measured ends where it does.
                    let cut = if i < jwt_run_end {
                        jwt_run_end
                    } else {
                        i + run(i, alnum_dash_under_dot)
                    };
                    jwt_run_end = cut;
                    if cut != jwt_cut_dead
                        && let Some(q) = cut_at(s, cut, cx, &mut runs)
                    {
                        let mut joined = b[i..cut].to_vec();
                        joined.extend_from_slice(&b[q..q + run(q, alnum_dash_under_dot)]);
                        match jwt_at(&joined) {
                            Ok(e) if e > cut - i && long_enough(e) => {
                                end = Some(q + e - (cut - i));
                            }
                            _ => jwt_cut_dead = cut,
                        }
                    }
                    // No later start inside this first part can be a JWT either.
                    if end.is_none()
                        && let Err(one) = found
                    {
                        jwt_dead = i + one;
                    }
                }
            }
        }
        match end {
            Some(end) => {
                // The rest of the token, when one splitter cut it (PR #53 audit).
                let runs = runs.get_or_insert_with(|| Runs::new(s));
                let end = tail_end(s, end, cx, Some(runs), false).unwrap_or(end);
                out.replace(i, end, REDACTED);
                cx.n += 1;
                i = end;
            }
            None => i += 1,
        }
    }
    out.finish(cx)
}

/// The shortest rest of a token that a placeholder takes across a splitter ([`tail_end`]).
pub const TAIL_CHARS: usize = 8;

/// The end of one splitter at byte `i` of `s` (PR #53 audit): where a removed terminal control
/// sequence stood ([`Cx::bounds`], no bytes); a control character (CR LF as one); one terminal
/// control sequence, raw or written ([`esc_at`], [`sequence_end`], over `runs`); an invisible
/// character ([`hidden_char`]); or, after any run of `\`, the written escape of a control
/// character (`\n`, `\r`, `\r\n` at one escape level, `\t`, `\b`, `\f`, `\a`, `\v`, `\e`, `\0`,
/// `\xXX`, `\uXXXX`, `\u{…}`) or of an invisible one.
fn splitter_end(s: &str, i: usize, cx: &Cx, runs: Option<&Runs<'_>>) -> Option<usize> {
    if cx.bound_at(i) {
        return Some(i);
    }
    let b = s.as_bytes();
    let c = s.get(i..)?.chars().next()?;
    if c == '\r' && b.get(i + 1) == Some(&b'\n') {
        return Some(i + 2);
    }
    if let Some(runs) = runs
        && let Some(end) = esc_at(runs, i).and_then(|esc| sequence_end(runs, &esc))
    {
        return Some(end);
    }
    if hidden_char(c) {
        return Some(i + c.len_utf8());
    }
    if c != '\\' {
        return None;
    }
    let run = b[i..].iter().take_while(|x| **x == b'\\').count();
    let j = i + run;
    let hidden = |code: u32| char::from_u32(code).is_some_and(hidden_char);
    let hex = |from: usize, len: usize| {
        b.get(from..from + len)
            .filter(|h| h.iter().all(u8::is_ascii_hexdigit))
            .and_then(|_| u32::from_str_radix(&s[from..from + len], 16).ok())
    };
    match b.get(j)? {
        b'n' | b't' | b'b' | b'f' | b'a' | b'v' | b'e' | b'0' => Some(j + 1),
        b'r' => {
            // `\r\n` at one escape level is one line break.
            let k = j + 1;
            let again = b.get(k..k + run) == Some(&b[i..j]) && b.get(k + run) == Some(&b'n');
            Some(if again { k + run + 1 } else { k })
        }
        b'x' => hex(j + 1, 2).filter(|c| hidden(*c)).map(|_| j + 3),
        b'u' if b.get(j + 1) == Some(&b'{') => {
            let digits = b[j + 2..]
                .iter()
                .take_while(|h| h.is_ascii_hexdigit())
                .count();
            ((1..=6).contains(&digits) && b.get(j + 2 + digits) == Some(&b'}'))
                .then(|| hex(j + 2, digits))
                .flatten()
                .filter(|c| hidden(*c))
                .map(|_| j + 3 + digits)
        }
        b'u' => hex(j + 1, 4).filter(|c| hidden(*c)).map(|_| j + 5),
        _ => None,
    }
}

/// The end of an SGR's leftover `[` parameters `m` at byte `j` of `b` (its `ESC` gone).
fn sgr_leftover_end(b: &[u8], j: usize) -> Option<usize> {
    if b.get(j) != Some(&b'[') {
        return None;
    }
    let params = b[j + 1..]
        .iter()
        .take_while(|c| c.is_ascii_digit() || matches!(c, b';' | b':'))
        .count();
    (b.get(j + 1 + params) == Some(&b'm')).then_some(j + 2 + params)
}

/// A character that can split a key unseen: a control character, an invisible one
/// ([`lil_parse::is_invisible`]), or U+FFFE or U+FFFF, which no text may hold (PR #53
/// re-audit).
fn hidden_char(c: char) -> bool {
    c.is_control() || lil_parse::is_invisible(c) || matches!(c, '\u{fffe}' | '\u{ffff}')
}

/// The end of the cut at byte `i` of `s`: exactly one splitter ([`splitter_end`]; two in a
/// row, written or raw, such as `\n\n`, `\u0007\u0007` or two SGRs, count as one, PR #53
/// re-audit) and any SGR leftover ([`sgr_leftover_end`]) after it, or an SGR leftover alone;
/// `None` when there is neither.
fn cut_end(s: &str, i: usize, cx: &Cx, runs: Option<&Runs<'_>>) -> Option<usize> {
    let b = s.as_bytes();
    let mut j = i;
    let mut crossed = false;
    if let Some(k) = splitter_end(s, j, cx, runs) {
        (j, crossed) = (k, true);
        if k > i
            && let Some(again) = splitter_end(s, k, cx, runs)
        {
            j = again;
        }
    }
    if let Some(k) = sgr_leftover_end(b, j) {
        (j, crossed) = (k, true);
    }
    crossed.then_some(j)
}

/// [`cut_end`] at byte `p` of `s`, with the runs of `\` built (once) only when a splitter that
/// holds an `ESC` can start there or after another splitter.
fn cut_at<'a>(s: &'a str, p: usize, cx: &Cx, runs: &mut Option<Runs<'a>>) -> Option<usize> {
    let esc = s
        .as_bytes()
        .get(p)
        .is_some_and(|c| !c.is_ascii_graphic() || matches!(c, b'\\' | b'%' | b'&'));
    let runs = if esc {
        Some(&*runs.get_or_insert_with(|| Runs::new(s)))
    } else {
        None
    };
    cut_end(s, p, cx, runs)
}

/// Where the rest of a token one splitter cut off ends, when its placeholder ends at byte `i`
/// of `s` (PR #53 audit): across the cut ([`cut_end`]), or, with `direct`, right after it, a
/// run of [`TAIL_CHARS`] or more of `A-Z a-z 0-9 _ -`. `None` when there is none, so a word
/// after a space always stays.
fn tail_end(s: &str, i: usize, cx: &Cx, runs: Option<&Runs<'_>>, direct: bool) -> Option<usize> {
    let b = s.as_bytes();
    let j = match cut_end(s, i, cx, runs) {
        Some(j) => j,
        None if direct => i,
        None => return None,
    };
    let run = b[j.min(b.len())..]
        .iter()
        .take_while(|c| alnum_dash_under(**c))
        .count();
    (run >= TAIL_CHARS).then_some(j + run)
}

/// Every Credential Manager target replaced: the suite's name or its name before the rename
/// (any case, not inside a longer word), an optional `-<channel>`, `/`, then the name up to a
/// space, quote, backslash or closing bracket, or, for a quoted target, to its quote.
fn targets(s: &str, cx: &mut Cx) -> String {
    let b = s.as_bytes();
    let runs = Runs::new(s);
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'-';
    let mut out = Out::new(s);
    let mut i = 0;
    while i < b.len() {
        let could_start = matches!(b[i], b'L' | b'l' | b'W' | b'w');
        if !could_start || !starts_word(s, i, |c| c.is_ascii() && word(c as u8), cx) {
            i += 1;
            continue;
        }
        let head = [names::APP_NAME, names::LEGACY_APP_NAME]
            .iter()
            .find_map(|h| {
                let end = i + h.len();
                b.get(i..end)
                    .is_some_and(|w| w.eq_ignore_ascii_case(h.as_bytes()))
                    .then_some(end)
            });
        let Some(mut j) = head else {
            i += 1;
            continue;
        };
        if b.get(j) == Some(&b'-') {
            let start = j + 1;
            j = start;
            while b.get(j).is_some_and(|c| word(*c)) {
                j += 1;
            }
            if j == start {
                i += 1;
                continue;
            }
        }
        if b.get(j) != Some(&b'/') {
            i += 1;
            continue;
        }
        let name = j + 1;
        let quote = i
            .checked_sub(1)
            .map(|q| b[q])
            .filter(|q| matches!(q, b'"' | b'\''));
        let mut end = name;
        match quote {
            Some(q) => {
                while b.get(end).is_some_and(|c| *c != q && *c != b'\n') {
                    end += 1;
                }
                // An escaped quote (`\"`) ends it too: its backslashes stay.
                if b.get(end) == Some(&q) {
                    while end > name && b[end - 1] == b'\\' {
                        end -= 1;
                    }
                }
            }
            None => loop {
                let from = end;
                // A plain SGR is stepped over, never stopped in at its `;`.
                while let Some(after) = plain_sgr_at(&runs, end) {
                    end = after;
                }
                while b.get(end).is_some_and(|c| {
                    !(c.is_ascii_whitespace()
                        || matches!(
                            c,
                            b'"' | b'\''
                                | b'\\'
                                | b','
                                | b';'
                                | b')'
                                | b']'
                                | b'}'
                                | b'<'
                                | b'>'
                                | b'`'
                        ))
                }) {
                    end += 1;
                }
                if end == from {
                    break;
                }
            },
        }
        if end == name {
            i += 1;
            continue;
        }
        out.replace(i, end, REDACTED);
        cx.n += 1;
        i = end;
    }
    out.finish(cx)
}

/// Every e-mail address (`[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}`, leftmost and
/// longest as a regex finds it) replaced. A local part that would start inside a JSON escape
/// (`\n…`) starts after it, so the JSON stays JSON.
fn emails(s: &str, cx: &mut Cx) -> String {
    let b = s.as_bytes();
    let local = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'%' | b'+' | b'-');
    let domain = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-');
    let mut out = Out::new(s);
    let mut i = 0;
    while let Some(off) = b.get(i..).and_then(|r| r.iter().position(|c| *c == b'@')) {
        let at = i + off;
        i = at + 1;
        let mut start = at;
        while start > out.last && local(b[start - 1]) {
            start -= 1;
        }
        if start > 0 && b[start - 1] == b'\\' {
            let backslashes = b[..start].iter().rev().take_while(|c| **c == b'\\').count();
            if backslashes % 2 == 1 {
                start += 1;
            }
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
            out.replace(start, end, REDACTED);
            cx.n += 1;
            i = end;
        }
    }
    out.finish(cx)
}

/// How the key before a value was quoted: what a bare value's replacement is wrapped in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Quote {
    None,
    Double,
    Single,
    /// `\"key\"` inside a JSON string, with this many backslashes (`\\\"` twice escaped).
    Escaped(usize),
}

/// The odd run of backslashes followed by `"` at `k`, if one is there: its length (`runs` are
/// `b`'s).
fn escaped_quote_at(runs: &Runs<'_>, k: usize) -> Option<usize> {
    let b = runs.bytes();
    let run = runs.at(k);
    (run % 2 == 1 && b.get(k + run) == Some(&b'"')).then_some(run)
}

/// Every value under a scrub-word key replaced (rule 11, module docs).
fn keys(s: &str, cx: &mut Cx) -> String {
    let b = s.as_bytes();
    let runs = Runs::new(s);
    let key_byte = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.');
    let spaces = |mut k: usize| {
        while matches!(b.get(k), Some(b' ' | b'\t')) {
            k += 1;
        }
        k
    };
    let mut out = Out::new(s);
    let mut i = 0;
    while i < b.len() {
        if !key_byte(b[i]) || !starts_word(s, i, |c| c.is_ascii() && key_byte(c as u8), cx) {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && key_byte(b[i]) {
            i += 1;
        }
        let key = &s[start..i];
        if !holds_scrub_word(key) || key.to_ascii_lowercase().ends_with(".rs") {
            continue;
        }
        let mut k = i;
        let quote = if let Some(run) = escaped_quote_at(&runs, k) {
            k += run + 1;
            Quote::Escaped(run)
        } else {
            match b.get(k) {
                Some(b'"') => {
                    k += 1;
                    Quote::Double
                }
                Some(b'\'') => {
                    k += 1;
                    Quote::Single
                }
                _ => Quote::None,
            }
        };
        let after_key = k;
        k = spaces(k);
        let separator = match b.get(k) {
            Some(b'=') => true,
            Some(b':') => b.get(k + 1) != Some(&b':') && (k == 0 || b[k - 1] != b':'),
            _ => false,
        };
        let value = if separator {
            value_at(&runs, spaces(k + 1), quote)
        } else if key.starts_with('-') || opens_pair(b, start, quote) {
            // A flag's next argument, or a pair's second element (`("API_KEY", "…")`).
            flag_value(&runs, after_key, quote)
        } else {
            None
        };
        let Some((value_start, value_end, with)) = value else {
            continue;
        };
        out.replace(value_start, value_end, &with);
        cx.n += 1;
        i = value_end;
    }
    out.finish(cx)
}

/// Whether the quoted key starting at `start` is the first element of a `Debug` or tuple pair:
/// its opening quote, the same as its closing one (escaped as it is), comes right after a `(`,
/// spaces apart.
fn opens_pair(b: &[u8], start: usize, quote: Quote) -> bool {
    let opening: Vec<u8> = match quote {
        Quote::None => return false,
        Quote::Double => b"\"".to_vec(),
        Quote::Single => b"'".to_vec(),
        Quote::Escaped(run) => [vec![b'\\'; run], vec![b'"']].concat(),
    };
    let Some(mut j) = start.checked_sub(opening.len()) else {
        return false;
    };
    if b.get(j..start) != Some(opening.as_slice()) || (j > 0 && b[j - 1] == b'\\') {
        return false;
    }
    while j > 0 && matches!(b[j - 1], b' ' | b'\t') {
        j -= 1;
    }
    j > 0 && b[j - 1] == b'('
}

/// The argument after a scrub-word flag (`--api-key`) that ends at `k`: the next element of an
/// array (`"--token", "…"`) or the next space-separated word. Its start, its end and what
/// replaces it.
fn flag_value(runs: &Runs<'_>, k: usize, quote: Quote) -> Option<(usize, usize, String)> {
    let b = runs.bytes();
    let mut j = k;
    while matches!(b.get(j), Some(b' ' | b'\t')) {
        j += 1;
    }
    if quote != Quote::None {
        // In an array: a comma, then the next quoted element.
        if b.get(j) != Some(&b',') {
            return None;
        }
        j += 1;
        while matches!(b.get(j), Some(b' ' | b'\t')) {
            j += 1;
        }
        let quoted = matches!(b.get(j), Some(b'"' | b'\'')) || escaped_quote_at(runs, j).is_some();
        return quoted.then(|| value_at(runs, j, quote)).flatten();
    }
    // Space-separated, and not another flag.
    if j == k || b.get(j).is_none_or(|c| *c == b'-') {
        return None;
    }
    value_at(runs, j, Quote::None)
}

/// The value starting at byte `k`: its start, its end and what replaces it; `None` for no
/// value or one that is `<redacted>` already.
fn value_at(runs: &Runs<'_>, k: usize, quote: Quote) -> Option<(usize, usize, String)> {
    let s = runs.text;
    // A value that starts with plain SGRs: they go with it, and what follows them is parsed
    // as a value (quoted, braced or bare).
    let mut lead = k;
    while let Some(after) = plain_sgr_at(runs, lead) {
        lead = after;
    }
    if lead > k {
        return value_at(runs, lead, quote).map(|(_, end, with)| (k, end, with));
    }
    let b = s.as_bytes();
    let bare = |inner: &str| match quote {
        Quote::Double => format!("\"{inner}\""),
        Quote::Escaped(run) => {
            let slashes = "\\".repeat(run);
            format!("{slashes}\"{inner}{slashes}\"")
        }
        Quote::None | Quote::Single => inner.to_string(),
    };
    // A TOML multi-line string (`'''…'''`, `"""…"""`, or `"""` escaped any number of times):
    // to its closing delimiter, or, never closed, to the end of its line.
    let escaped_triple = escaped_quote_at(runs, k).and_then(|run| {
        let one = format!("{}\"", "\\".repeat(run));
        s[k..].starts_with(&one.repeat(3)).then(|| one.repeat(3))
    });
    let triple = ["'''", "\"\"\""]
        .iter()
        .find(|d| s[k..].starts_with(**d))
        .map(|d| (*d).to_string())
        .or(escaped_triple);
    if let Some(delim) = triple {
        let inner = k + delim.len();
        let (close, end) = match s[inner..].find(&delim) {
            Some(p) => (inner + p, inner + p + delim.len()),
            None => {
                let line_end = s[inner..].find('\n').map_or(s.len(), |p| inner + p);
                (line_end, line_end)
            }
        };
        return (s[inner..close] != *REDACTED)
            .then(|| (k, end, format!("{delim}{REDACTED}{delim}")));
    }
    if let Some(run) = escaped_quote_at(runs, k) {
        // A string escaped `run` times: to the same run before a `"`.
        let inner = k + run + 1;
        let closing = format!("{}\"", "\\".repeat(run));
        let close = s[inner..].find(&closing).map_or(s.len(), |p| inner + p);
        let end = (close + closing.len()).min(s.len());
        let slashes = "\\".repeat(run);
        return (s[inner..close] != *REDACTED)
            .then(|| (k, end, format!("{slashes}\"{REDACTED}{slashes}\"")));
    }
    match *b.get(k)? {
        open @ (b'"' | b'\'') => {
            let mut j = k + 1;
            while j < b.len() && b[j] != open {
                j += if open == b'"' && b[j] == b'\\' { 2 } else { 1 };
            }
            let close = j.min(b.len());
            let end = (close + 1).min(b.len());
            let quote = char::from(open);
            (s.get(k + 1..close) != Some(REDACTED))
                .then(|| (k, end, format!("{quote}{REDACTED}{quote}")))
        }
        b'{' | b'[' => Some((k, balanced_end(b, k), bare(REDACTED))),
        _ => {
            // `Some("…")`, `Secret("…")`: a `Debug` call, to its closing parenthesis.
            let ident = b[k..]
                .iter()
                .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_')
                .count();
            if ident > 0 && b.get(k + ident) == Some(&b'(') {
                return Some((k, balanced_end(b, k + ident), bare(REDACTED)));
            }
            let stop = |j: usize| {
                b[j].is_ascii_whitespace()
                    || matches!(
                        b[j],
                        b',' | b';' | b'}' | b']' | b')' | b'"' | b'\'' | b'&' | b'<' | b'>'
                    )
                    || (b[j] == b'\\' && escaped_quote_at(runs, j).is_some())
            };
            let run_end = |from: usize| {
                let mut j = from;
                while j < b.len() {
                    // A plain SGR is stepped over, never stopped in at its `;`.
                    if let Some(after) = plain_sgr_at(runs, j) {
                        j = after;
                    } else if stop(j) {
                        break;
                    } else {
                        j += 1;
                    }
                }
                j
            };
            let mut end = run_end(k);
            if end == k {
                return None;
            }
            let word = &s[k..end];
            if ["bearer", "basic", "digest", "token"]
                .iter()
                .any(|w| word.eq_ignore_ascii_case(w))
                && b.get(end) == Some(&b' ')
            {
                let next = run_end(end + 1);
                if next > end + 1 {
                    end = next;
                }
            }
            Some((k, end, bare(REDACTED)))
        }
    }
}

/// The end (one past the closing bracket) of the `{…}`, `[…]` or `(…)` opening at `k`, strings
/// and escapes skipped; the text's end when it never closes.
fn balanced_end(b: &[u8], k: usize) -> usize {
    let (mut depth, mut j, mut in_string) = (0usize, k, false);
    while j < b.len() {
        match b[j] {
            b'\\' => j += 1,
            b'"' => in_string = !in_string,
            b'{' | b'[' | b'(' if !in_string => depth += 1,
            b'}' | b']' | b')' if !in_string => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return (j + 1).min(b.len());
                }
            }
            _ => {}
        }
        j += 1;
    }
    b.len()
}

/// The substitution for one PC: [`Terms`]' forms, worked out once.
#[derive(Debug, Clone)]
pub struct Scrubber {
    compiled: Compiled,
}

impl Scrubber {
    /// The substitution for `terms` as given: Windows is asked nothing.
    pub fn new(terms: &Terms) -> Self {
        Scrubber {
            compiled: terms.compile_with(|_| None, |_| None),
        }
    }

    /// The substitution for `terms` on this PC: Windows is asked for the long name and the 8.3
    /// short name of the profile folder and of the folders on a local drive.
    pub fn on_this_pc(terms: &Terms) -> Self {
        Scrubber {
            compiled: terms.compile_with(long_name, short_name),
        }
    }

    /// The substitution for this process's PC: `env`'s profile folder and computer names, and
    /// the Claude Code profile `labels` and folders (`names`) the caller knows.
    pub fn for_env(env: &lil_platform::Env, labels: &[String], names: &[String]) -> Self {
        let terms = Terms {
            labels: labels.to_vec(),
            profile_dir: Some(env.user_profile().to_string_lossy().into_owned()),
            machine: env.computer_name(),
            machine_names: env.dns_host_name().into_iter().collect(),
            names: names.to_vec(),
        };
        Scrubber::on_this_pc(&terms)
    }

    /// `s` with the substitution made (module docs).
    pub fn text(&self, s: &str) -> String {
        self.compiled.text(s).0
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
        let scrub = Scrubber::new(&terms);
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

    /// The profile folder, the account name and a Claude Code profile's folder are scrubbed in
    /// their long form and their 8.3 short form, whichever of the two the environment and the
    /// caller give, and so is the second folder with each part of its path in either form.
    #[test] // spec: ARCH-121, QA-093
    fn a_folder_is_scrubbed_in_both_forms_whichever_is_given() {
        use lil_platform::fs::{long_name, short_name};
        let tmp = tempfile::tempdir().unwrap();
        let profile = tmp.path().join("Long Profile Name");
        let middle = profile.join("Long Middle Folder");
        let config = middle.join("Long Config Folder");
        std::fs::create_dir_all(&config).unwrap();
        // Both asked of Windows: the temp folder may itself be given in short form.
        let forms = |p| [long_name(p).unwrap(), short_name(p).unwrap()];
        let (profiles, middles, configs) = (forms(&profile), forms(&middle), forms(&config));
        if profiles[0].file_name() == profiles[1].file_name() {
            println!("8.3 names are off on this volume: the two forms can't be told apart");
            return;
        }
        let mut kept = Vec::new();
        for given in [0, 1] {
            let env = lil_platform::Env::with_roots(
                lil_platform::Channel::Test("ab12cd34".into()),
                lil_platform::Roots {
                    roaming: tmp.path().join("roaming"),
                    local: tmp.path().join("local"),
                    user_profile: profiles[given].clone(),
                },
                "S-1-5-21-1000-2000-3000-1001".into(),
            );
            let folder = configs[given].display().to_string();
            let scrub = Scrubber::for_env(&env, &[], &[folder]);
            let mut check = |text: String, want: &str| {
                let got = scrub.text(&text);
                if got != want {
                    kept.push(format!("given {given}: {text:?} -> {got:?}"));
                }
            };
            for p in &profiles {
                let name = p.file_name().unwrap().display();
                check(format!("by {name}."), "by <user>.");
                check(format!(r"in {}\x", p.display()), r"in %USERPROFILE%\x");
                for (m, c) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                    let m = p.join(middles[m].file_name().unwrap());
                    let c = m.join(configs[c].file_name().unwrap());
                    check(format!(r"in {}\x", c.display()), r"in <redacted>\x");
                }
            }
        }
        assert!(kept.is_empty(), "{}", kept.join("\n"));
    }

    /// The same with made-up answers for Windows, so on a volume with no 8.3 names too.
    #[test] // spec: ARCH-121
    fn both_forms_are_scrubbed_from_what_windows_answers() {
        const PROFILE: [&str; 2] = [
            r"C:\Users\Fake\Long Profile Name",
            r"C:\Users\Fake\LONGPR~1",
        ];
        const CONFIG: [&str; 2] = [
            r"C:\Users\Fake\Long Profile Name\Long Middle Folder\Long Config Folder",
            r"C:\Users\Fake\LONGPR~1\LONGMI~1\LONGCO~1",
        ];
        for given in [0, 1] {
            let terms = Terms {
                profile_dir: Some(PROFILE[given].into()),
                names: vec![CONFIG[1 - given].into()],
                ..Terms::default()
            };
            let answer = |dir: &str, form: usize| {
                let known = if PROFILE.contains(&dir) {
                    PROFILE
                } else {
                    CONFIG
                };
                Some(known[form].to_string())
            };
            let scrub = Scrubber {
                compiled: terms.compile_with(|dir| answer(dir, 0), |dir| answer(dir, 1)),
            };
            for (text, want) in [
                (
                    r"in C:\Users\Fake\Long Profile Name\x",
                    r"in %USERPROFILE%\x",
                ),
                (r"in C:\Users\Fake\LONGPR~1\x", r"in %USERPROFILE%\x"),
                ("by Long Profile Name.", "by <user>."),
                ("by LONGPR~1.", "by <user>."),
                (CONFIG[0], "<redacted>"),
                (CONFIG[1], "<redacted>"),
                (
                    r"C:\Users\Fake\LONGPR~1\Long Middle Folder\LONGCO~1\x",
                    r"<redacted>\x",
                ),
            ] {
                assert_eq!(scrub.text(text), want, "{} given: {text}", PROFILE[given]);
            }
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
