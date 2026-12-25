//! The redaction the diagnostics bundle and the toasts share (ARCH-121, QA-084, AI-092;
//! Appendix G "Diagnostics" and "Toast XML"). It is infrastructure below both and names no
//! other module of the crate, so the notifier redacts without naming `diagnostics` (PR #53).
//!
//! [`Compiled::text`] runs these rules over every entry, in order, and then again until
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
//!    `suite.toml`, and any other name given, as written or JSON-escaped: `<redacted>`. A
//!    folder on a local drive goes with each part of its path in its long form or its 8.3 short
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
//! right before it as a boundary.
//!
//! In `suite.toml` the TOML is read first ([`Redactor::toml`]): every value under a scrub-word
//! key or table, and each `[[claude_code.profiles]]` `label`; then the rules above over the
//! whole file, comments included. A `suite.toml` that doesn't parse is redacted line by line,
//! multi-line values included.
//!
//! **The marked pass** (PDF-R17): [`Compiled::marked`] and [`Compiled::toml_marked`] make the
//! same text as the plain pass, and say each replacement as a [`Removed`] `{kind, start, len}`
//! ([`kind`]), its span the placeholder in the text it returns, in bytes. A replacement a later
//! rule took into its own (a profile folder inside a scrub-word value) keeps its kind and spans
//! what took it, so there is one [`Removed`] per replacement the plain pass counts.

use lil_platform::fs::drive_kind;
use lil_platform::path_text::{
    KnownFolders, Profile, ProfileForm, folder_at, long_name, separator_at, short_name,
};
use lil_platform::{Env, names};

/// How many decode-and-redact passes [`Redactor::text`] makes at most.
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

/// The kinds of thing a replacement removes ([`Removed`]): the redaction's, by rule (module
/// docs), and the diagnostics bundle's own, which its preview counts and marks by the same
/// names (Appendix M "Bundles and the redaction preview").
pub mod kind {
    /// Rule 1 and a `[[claude_code.profiles]]` `label`: a profile label or folder.
    pub const NAME: &str = "name";
    /// Rule 2: the user-profile folder.
    pub const PROFILE: &str = "profile";
    /// Rule 3: a Windows SID.
    pub const SID: &str = "sid";
    /// Rule 4: an `open/` link's target.
    pub const LINK: &str = "link";
    /// Rule 5: a deny link's token.
    pub const TOKEN: &str = "token";
    /// Rule 6: a well-known secret format.
    pub const SECRET: &str = "secret";
    /// Rule 7: a Credential Manager target.
    pub const CREDENTIAL: &str = "credential";
    /// Rule 8: an e-mail address.
    pub const EMAIL: &str = "email";
    /// Rule 9: the account name.
    pub const USER: &str = "user";
    /// Rule 10: the computer name.
    pub const MACHINE: &str = "machine";
    /// Rule 11 and a `suite.toml` value under a scrub-word key or table.
    pub const KEY: &str = "key";
    /// The path rule's `<path>` and `lil:<link>`.
    pub const PATH: &str = "path";
    /// The shareable bundle's numbered names: `custom node <n>`, `model <n>`, `file <n>`,
    /// `inbox file <n>` and `finding <n>`.
    pub const CUSTOM_NODE: &str = "custom_node";
    pub const MODEL: &str = "model";
    pub const FILE: &str = "file";
    pub const INBOX_FILE: &str = "inbox_file";
    pub const FINDING: &str = "finding";
    /// The shareable bundle's numbered names of yours, taken by their keys: `project <n>`,
    /// `asset <n>` and `collection <n>`.
    pub const PROJECT: &str = "project";
    pub const ASSET: &str = "asset";
    pub const COLLECTION: &str = "collection";
    /// What a crash said, which the shareable bundle leaves out.
    pub const CRASH_MESSAGE: &str = "crash_message";
}

/// One replacement of the marked pass (module docs): its [`kind`], and where what stands in
/// for it is in the text, in bytes. A `len` of 0 is a replacement whose text is no longer in
/// the text (a cut took it, or it was in a file's name), counted and not marked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Removed {
    pub kind: &'static str,
    pub start: usize,
    pub len: usize,
}

/// One edit of a text: its bytes `start..end` became `len` bytes.
pub type Edit = (usize, usize, usize);

/// Moves `marks`, each in a text's bytes, through `edits` of that text (in order, none
/// overlapping), into the edited text's bytes. A mark an edit touches spans that edit's
/// replacement too; one of `len` 0 stays of `len` 0.
pub fn move_marks(marks: &mut [Removed], edits: &[Edit]) {
    if edits.is_empty() {
        return;
    }
    let from = |p: usize| {
        let mut shift = 0isize;
        for &(start, end, len) in edits {
            if p <= start {
                break;
            }
            if p < end {
                return start.saturating_add_signed(shift);
            }
            shift += len as isize - (end - start) as isize;
        }
        p.saturating_add_signed(shift)
    };
    let to = |p: usize| {
        let mut shift = 0isize;
        for &(start, end, len) in edits {
            if p <= start {
                break;
            }
            if p < end {
                return start.saturating_add_signed(shift) + len;
            }
            shift += len as isize - (end - start) as isize;
        }
        p.saturating_add_signed(shift)
    };
    for m in marks {
        let start = from(m.start);
        let end = if m.len == 0 {
            start
        } else {
            to(m.start + m.len)
        };
        (m.start, m.len) = (start, end.saturating_sub(start));
    }
}

/// What the bundle redacts beyond the fixed rules.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Redactor {
    /// The Claude Code profile labels of `suite.toml` (`[[claude_code.profiles]] {id, label,
    /// config_dir}`, AI-088).
    pub labels: Vec<String>,
    /// The user-profile folder.
    pub profile_dir: Option<String>,
    /// The computer name (`COMPUTERNAME`).
    pub machine: Option<String>,
    /// Other names of the computer (its DNS host name).
    pub machine_names: Vec<String>,
    /// Other names redacted as the labels are (each profile's `config_dir`).
    pub names: Vec<String>,
}

impl Redactor {
    /// `s` redacted, and how many replacements were made.
    pub fn text(&self, s: &str) -> (String, u32) {
        self.compile().text(s)
    }

    /// The `suite.toml` text `doc` redacted, and how many replacements were made.
    pub fn toml(&self, doc: &str) -> (String, u32) {
        self.compile().toml(doc)
    }

    /// The forms to look for, worked out once (a folder's long name and its 8.3 short name are
    /// asked of Windows here).
    pub(crate) fn compile(&self) -> Compiled {
        self.compile_with(long_name, short_name)
    }

    /// [`Redactor::compile`] with a folder's long name from `long` and its 8.3 short name from
    /// `short` ([`KnownFolders::with_forms`]).
    pub(crate) fn compile_with(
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

/// The error of a marked pass with no private-use characters free to mark its replacements
/// with ([`Compiled::toml_marked`], the bundle's sentinels): the text holds nearly all of them.
pub(crate) fn no_free_marks() -> std::io::Error {
    std::io::Error::other(
        "the bundle's files hold too many private-use characters to mark its redactions",
    )
}

/// What a bundle redacts beyond the fixed rules on this PC: the profile labels and folders of
/// `suite_toml` (the text of `suite.toml`, when there is one), the user-profile folder and the
/// computer's names.
pub(crate) fn redactor_for(env: &Env, suite_toml: Option<&str>) -> Redactor {
    let profiles = |key: &str| {
        suite_toml
            .map(|doc| profile_values(doc, key))
            .unwrap_or_default()
    };
    Redactor {
        labels: profiles("label"),
        profile_dir: Some(env.user_profile().display().to_string()),
        machine: env.computer_name(),
        machine_names: env.dns_host_name().into_iter().collect(),
        names: profiles("config_dir"),
    }
}

/// Whether `a` and `b` are the same text in any letter case.
fn same_text(a: &str, b: &str) -> bool {
    a.chars()
        .flat_map(char::to_lowercase)
        .eq(b.chars().flat_map(char::to_lowercase))
}

/// A [`Redactor`] with its forms worked out, for redacting many lines.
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
    /// The marked pass's replacements so far, in the text the last rule returned; `None` in
    /// the plain pass.
    marks: Option<Vec<Removed>>,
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
    edits: Vec<Edit>,
    /// Each replacement's kind and where it starts in `out` (the marked pass, module docs).
    removed: Vec<Removed>,
}

impl<'a> Out<'a> {
    fn new(s: &'a str) -> Self {
        Out {
            s,
            out: String::with_capacity(s.len()),
            last: 0,
            edits: Vec::new(),
            removed: Vec::new(),
        }
    }

    /// `s[start..end]` (at or after the previous replacement's end) becomes `with`: a decoding,
    /// not a replacement that is counted.
    fn replace(&mut self, start: usize, end: usize, with: &str) {
        self.out.push_str(&self.s[self.last..start]);
        self.out.push_str(with);
        self.edits.push((start, end, with.len()));
        self.last = end;
    }

    /// [`Out::replace`] of a value the redaction removes, of `kind`; the caller counts it.
    fn redact(&mut self, start: usize, end: usize, with: &str, kind: &'static str) {
        self.out.push_str(&self.s[self.last..start]);
        self.removed.push(Removed {
            kind,
            start: self.out.len(),
            len: with.len(),
        });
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
        if let Some(marks) = cx.marks.as_mut() {
            move_marks(marks, &self.edits);
            marks.append(&mut self.removed);
        }
        self.out
    }
}

impl Compiled {
    /// [`Redactor::text`] (module docs): the rules over the text as it came; then, when it holds
    /// terminal control sequences, the rules again over it with them stripped (where each
    /// stood is a word boundary), so stripping never undoes what the first round caught.
    pub(crate) fn text(&self, s: &str) -> (String, u32) {
        let mut cx = Cx::default();
        let text = self.rounds(s, &mut cx);
        // Every test of the rules checks the marked pass too.
        #[cfg(test)]
        self.check_marked(s, &text, cx.n);
        (text, cx.n)
    }

    /// The marked pass of `s` makes `text`, with one mark per replacement of the `n` counted,
    /// each on a placeholder of the text.
    #[cfg(test)]
    fn check_marked(&self, s: &str, text: &str, n: u32) {
        let (marked, marks) = self.marked(s, Vec::new());
        assert_eq!(marked, text, "the marked pass of {s:?}");
        assert_eq!(marks.len(), n as usize, "{s:?}: {marks:?}");
        for m in marks.iter().filter(|m| m.len > 0) {
            let shown = text.get(m.start..m.start + m.len).unwrap_or_default();
            assert!(
                PLACEHOLDERS.iter().any(|p| shown.contains(p)),
                "{s:?}: {m:?} marks {shown:?} in {text:?}"
            );
        }
    }

    /// The marked pass (module docs): [`Compiled::text`]'s text, and its replacements, after
    /// `marks`, the replacements made in `s` before (in its bytes), moved with every edit;
    /// sorted by where they start.
    pub(crate) fn marked(&self, s: &str, marks: Vec<Removed>) -> (String, Vec<Removed>) {
        let mut cx = Cx {
            marks: Some(marks),
            ..Cx::default()
        };
        let text = self.rounds(s, &mut cx);
        let mut marks = cx.marks.unwrap_or_default();
        marks.sort_by_key(|m| (m.start, m.len));
        (text, marks)
    }

    /// [`Compiled::text`]'s rounds, before and after the strip.
    fn rounds(&self, s: &str, cx: &mut Cx) -> String {
        let first = self.passes(s, cx);
        let Some((stripped, bounds, edits)) = strip_terminal(&first) else {
            return first;
        };
        cx.bounds = bounds;
        if let Some(marks) = cx.marks.as_mut() {
            move_marks(marks, &edits);
        }
        self.passes(&stripped, cx)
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
        let mut s = replace_folders(&s, folder_at, REDACTED, kind::NAME, cx);
        for word in &self.words {
            s = replace_literal(&s, word, REDACTED, kind::NAME, cx);
        }
        let s = self.profile(&s, cx);
        let s = sids(&s, cx);
        let s = open_payloads(&s, cx);
        let s = deny_tokens(&s, cx);
        let s = known_tokens(&s, cx);
        let s = targets(&s, cx);
        let mut s = emails(&s, cx);
        for user in &self.users {
            s = replace_literal(&s, user, USER, kind::USER, cx);
        }
        for form in &self.machines {
            s = replace_literal(&s, form, MACHINE, kind::MACHINE, cx);
        }
        keys(&s, cx)
    }

    /// [`Redactor::toml`].
    pub(crate) fn toml(&self, doc: &str) -> (String, u32) {
        let mut n = 0;
        let structured = match doc.parse::<toml_edit::DocumentMut>() {
            Ok(mut parsed) => {
                scrub_table(parsed.as_table_mut(), REDACTED, &mut n);
                scrub_labels(&mut parsed, REDACTED, &mut n);
                parsed.to_string()
            }
            Err(_) => scrub_lines(doc, &mut n, &mut Vec::new()),
        };
        let (text, m) = self.text(&structured);
        #[cfg(test)]
        {
            let (marked, marks) = self.toml_marked(doc).expect("free marks");
            assert_eq!(marked, text, "the marked pass of {doc:?}");
            assert_eq!(marks.len(), (n + m) as usize, "{doc:?}: {marks:?}");
        }
        (text, n + m)
    }

    /// The marked pass of [`Redactor::toml`] (module docs): its text and replacements. The
    /// values the TOML pass replaces are written between characters `doc` doesn't hold, read
    /// back as marks, and taken out again, so the text is the plain pass's.
    ///
    /// # Errors
    /// [`no_free_marks`]: `doc` holds nearly every private-use character, so none is free to
    /// mark with.
    pub(crate) fn toml_marked(&self, doc: &str) -> std::io::Result<(String, Vec<Removed>)> {
        let mut n = 0;
        let mut marks = Vec::new();
        let structured = match doc.parse::<toml_edit::DocumentMut>() {
            Ok(mut parsed) => {
                // Three private-use characters `doc` doesn't hold: before a key's value, before
                // a label, and after either.
                let free: Vec<char> = ('\u{f0000}'..='\u{ffffd}')
                    .filter(|c| !doc.contains(*c))
                    .take(3)
                    .collect();
                let &[key, label, close] = &free[..] else {
                    return Err(no_free_marks());
                };
                scrub_table(
                    parsed.as_table_mut(),
                    &format!("{key}{REDACTED}{close}"),
                    &mut n,
                );
                scrub_labels(&mut parsed, &format!("{label}{REDACTED}{close}"), &mut n);
                let wrapped = parsed.to_string();
                let mut out = String::with_capacity(wrapped.len());
                let mut open: Option<Removed> = None;
                for c in wrapped.chars() {
                    if c == key || c == label {
                        open = Some(Removed {
                            kind: if c == key { kind::KEY } else { kind::NAME },
                            start: out.len(),
                            len: 0,
                        });
                    } else if c == close {
                        if let Some(mut m) = open.take() {
                            m.len = out.len() - m.start;
                            marks.push(m);
                        }
                    } else {
                        out.push(c);
                    }
                }
                out
            }
            Err(_) => scrub_lines(doc, &mut n, &mut marks),
        };
        debug_assert_eq!(marks.len(), n as usize);
        Ok(self.marked(&structured, marks))
    }

    fn profile(&self, s: &str, cx: &mut Cx) -> String {
        if self.profile.is_empty() {
            return s.to_string();
        }
        replace_folders(
            s,
            |s, i| self.profile.match_at(s, i),
            PROFILE,
            kind::PROFILE,
            cx,
        )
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
        #[cfg(test)]
        RUN_BYTES.with(|n| n.set(n.get() + b.len()));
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

#[cfg(test)]
thread_local! {
    /// How many bytes [`Runs::new`] has read on this thread: the redaction's work on runs of
    /// `\`, which must grow linearly with the text.
    static RUN_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many bytes [`known_tokens`] has read for token bodies on this thread: its work,
    /// which must grow linearly with the text.
    static TOKEN_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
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

/// `s` with every terminal control sequence removed (module docs, rule 0), where each run
/// of them stood (byte offsets in the result, ascending) and the runs removed (edits of `s`);
/// `None` when it has none. Nothing is put in their place, so a value a sequence split is whole
/// again.
fn strip_terminal(s: &str) -> Option<(String, Vec<usize>, Vec<Edit>)> {
    let maybe = ["\u{1b}", "1b", "1B", "\\e", "\\033", "&#27;"];
    if !maybe.iter().any(|m| s.contains(m)) {
        return None;
    }
    let b = s.as_bytes();
    let runs = Runs::new(s);
    let mut out = String::with_capacity(s.len());
    let mut bounds: Vec<usize> = Vec::new();
    let mut edits: Vec<Edit> = Vec::new();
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
        edits.push((i + esc.keep, end, 0));
        last = end;
        i = end;
    }
    if last == 0 {
        return None;
    }
    out.push_str(&s[last..]);
    Some((out, bounds, edits))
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
    kind: &'static str,
    cx: &mut Cx,
) -> String {
    let mut out = Out::new(s);
    let mut i = 0;
    while i < s.len() {
        if let Some(end) = folder_at(s, i) {
            out.redact(i, end, with, kind);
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
fn replace_literal(s: &str, literal: &str, with: &str, kind: &'static str, cx: &mut Cx) -> String {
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
            out.redact(i, end, with, kind);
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
                out.redact(i, j, SID, kind::SID);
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
        out.redact(from, end, REDACTED, kind::LINK);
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
                out.redact(token, token + 32, REDACTED, kind::TOKEN);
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

/// How many bytes of `b` from `from` `ok` holds, counted in [`known_tokens`]' work.
fn body_run(b: &[u8], from: usize, ok: fn(u8) -> bool) -> usize {
    let n = b[from.min(b.len())..]
        .iter()
        .take_while(|c| ok(**c))
        .count();
    #[cfg(test)]
    TOKEN_BYTES.with(|t| t.set(t.get() + n + 1));
    n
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
                out.redact(i, end, REDACTED, kind::SECRET);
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

/// `s` with each run of [`TAIL_CHARS`] or more of `A-Z a-z 0-9 _ -` (and any SGR leftover
/// `[…m` before it) glued right after a `<redacted>` taken into it, and how many were: the
/// toast path's step after each normalising, which removed the splitter between them (PR #53
/// audit).
pub(crate) fn glued_tails(s: &str) -> (String, u32) {
    let mut cx = Cx::default();
    if !s.contains(REDACTED) {
        return (s.to_string(), 0);
    }
    let mut out = Out::new(s);
    let mut from = 0;
    while let Some(at) = s[from..].find(REDACTED).map(|k| from + k) {
        let after = at + REDACTED.len();
        match tail_end(s, after, &cx, None, true) {
            Some(end) => {
                out.redact(at, end, REDACTED, kind::SECRET);
                cx.n += 1;
                from = end;
            }
            None => from = after,
        }
    }
    let n = cx.n;
    (out.finish(&mut cx), n)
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
        out.redact(i, end, REDACTED, kind::CREDENTIAL);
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
            out.redact(start, end, REDACTED, kind::EMAIL);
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
        out.redact(value_start, value_end, &with, kind::KEY);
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

/// Every value under a scrub-word key of `table`, at any depth, replaced by the string `with`
/// ([`REDACTED`], or it marked: [`Compiled::toml_marked`]).
fn scrub_table(table: &mut toml_edit::Table, with: &str, n: &mut u32) {
    for (key, item) in table.iter_mut() {
        if holds_scrub_word(key.get()) {
            match item {
                toml_edit::Item::Value(v) => replace_value(v, with, n),
                toml_edit::Item::None => {}
                _ => {
                    *item = toml_edit::value(with);
                    *n += 1;
                }
            }
            continue;
        }
        match item {
            toml_edit::Item::Table(t) => scrub_table(t, with, n),
            toml_edit::Item::ArrayOfTables(a) => {
                for t in a.iter_mut() {
                    scrub_table(t, with, n);
                }
            }
            toml_edit::Item::Value(v) => scrub_value(v, with, n),
            toml_edit::Item::None => {}
        }
    }
}

/// [`scrub_table`] inside an inline table or array.
fn scrub_value(value: &mut toml_edit::Value, with: &str, n: &mut u32) {
    match value {
        toml_edit::Value::InlineTable(t) => {
            for (key, v) in t.iter_mut() {
                if holds_scrub_word(key.get()) {
                    replace_value(v, with, n);
                } else {
                    scrub_value(v, with, n);
                }
            }
        }
        toml_edit::Value::Array(a) => {
            for v in a.iter_mut() {
                scrub_value(v, with, n);
            }
        }
        _ => {}
    }
}

/// `value` becomes the string `with` (`"<redacted>"`), keeping its spacing; one that is
/// [`REDACTED`] already stays.
fn replace_value(value: &mut toml_edit::Value, with: &str, n: &mut u32) {
    if value.as_str() == Some(REDACTED) || value.as_str() == Some(with) {
        return;
    }
    let decor = value.decor().clone();
    *value = toml_edit::Value::from(with);
    *value.decor_mut() = decor;
    *n += 1;
}

/// Each `[[claude_code.profiles]]` `label` (or an inline array's) replaced by the string `with`.
fn scrub_labels(doc: &mut toml_edit::DocumentMut, with: &str, n: &mut u32) {
    let Some(profiles) = doc
        .get_mut("claude_code")
        .and_then(|c| c.get_mut("profiles"))
    else {
        return;
    };
    match profiles {
        toml_edit::Item::ArrayOfTables(a) => {
            for t in a.iter_mut() {
                if let Some(toml_edit::Item::Value(v)) = t.get_mut("label") {
                    replace_value(v, with, n);
                }
            }
        }
        toml_edit::Item::Value(toml_edit::Value::Array(a)) => {
            for v in a.iter_mut() {
                if let Some(t) = v.as_inline_table_mut()
                    && let Some(label) = t.get_mut("label")
                {
                    replace_value(label, with, n);
                }
            }
        }
        _ => {}
    }
}

/// The header of a `[table]` or `[[array]]` line, if `line` is one.
fn header(line: &str) -> Option<String> {
    let t = line.trim();
    t.starts_with('[').then(|| {
        t.trim_start_matches('[')
            .split(']')
            .next()
            .unwrap_or_default()
            .split('.')
            .map(|p| p.trim().trim_matches('"').trim_matches('\''))
            .collect::<Vec<_>>()
            .join(".")
    })
}

/// Where a multi-line value opened on a `key = value` line ends: the closing `"""` or `'''` of
/// a multi-line string, or the `]` of an array that doesn't close on its line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Open {
    String(&'static str),
    Array,
}

/// The multi-line value `value` (the text after `=`) opens, if it does.
fn opens(value: &str) -> Option<Open> {
    let v = value.trim();
    for delim in ["\"\"\"", "'''"] {
        if let Some(rest) = v.strip_prefix(delim) {
            return (!rest.contains(delim)).then_some(Open::String(delim));
        }
    }
    let depth = v.bytes().fold(0i32, |d, c| match c {
        b'[' => d + 1,
        b']' => d - 1,
        _ => d,
    });
    (v.starts_with('[') && depth > 0).then_some(Open::Array)
}

/// A `suite.toml` that doesn't parse, line by line: a `key = value` line whose key holds a
/// scrub word, that sits in a table whose name holds one, or that is a profile's `label`, has
/// its value replaced, and the following lines of a multi-line value are left out. Each
/// replacement is in `marks` too.
fn scrub_lines(doc: &str, n: &mut u32, marks: &mut Vec<Removed>) -> String {
    let mut out = String::with_capacity(doc.len());
    let (mut scrubbed, mut profiles) = (false, false);
    let mut skipping: Option<Open> = None;
    for line in doc.split_inclusive('\n') {
        if let Some(open) = skipping {
            let closed = match open {
                Open::String(delim) => line.contains(delim),
                Open::Array => line.contains(']'),
            };
            if closed {
                skipping = None;
            }
            continue;
        }
        if let Some(name) = header(line) {
            scrubbed = holds_scrub_word(&name);
            profiles = name == "claude_code.profiles";
            out.push_str(line);
            continue;
        }
        if let Some(eq) = line.find('=') {
            let key = line[..eq].trim().trim_matches('"').trim_matches('\'');
            let value = line[eq + 1..].trim();
            let already = value.trim_matches('"').trim_matches('\'') == REDACTED;
            if !already
                && !line.trim_start().starts_with('#')
                && (scrubbed || holds_scrub_word(key) || (profiles && key == "label"))
            {
                out.push_str(&line[..=eq]);
                out.push_str(" \"");
                let label = profiles && key == "label" && !scrubbed && !holds_scrub_word(key);
                marks.push(Removed {
                    kind: if label { kind::NAME } else { kind::KEY },
                    start: out.len(),
                    len: REDACTED.len(),
                });
                out.push_str(REDACTED);
                out.push('"');
                if line.ends_with('\n') {
                    out.push('\n');
                }
                *n += 1;
                skipping = opens(value);
                continue;
            }
        }
        out.push_str(line);
    }
    out
}

/// Each `[[claude_code.profiles]]` `key` value of the `suite.toml` text `doc` (`label`,
/// `config_dir`); read line by line when the TOML doesn't parse.
pub(crate) fn profile_values(doc: &str, key: &str) -> Vec<String> {
    if let Ok(parsed) = doc.parse::<toml_edit::DocumentMut>() {
        let Some(profiles) = parsed.get("claude_code").and_then(|c| c.get("profiles")) else {
            return Vec::new();
        };
        let value = |t: &dyn toml_edit::TableLike| {
            t.get(key)
                .and_then(toml_edit::Item::as_str)
                .map(str::to_string)
        };
        return match profiles {
            toml_edit::Item::ArrayOfTables(a) => a.iter().filter_map(|t| value(t)).collect(),
            toml_edit::Item::Value(toml_edit::Value::Array(a)) => a
                .iter()
                .filter_map(|v| v.as_inline_table().and_then(|t| value(t)))
                .collect(),
            _ => Vec::new(),
        };
    }
    let mut values = Vec::new();
    let mut profiles = false;
    for line in doc.lines() {
        if let Some(name) = header(line) {
            profiles = name == "claude_code.profiles";
        } else if profiles
            && let Some((k, value)) = line.split_once('=')
            && k.trim().trim_matches('"') == key
        {
            let value = value.trim().trim_matches('"').trim_matches('\'');
            if !value.is_empty() {
                values.push(value.to_string());
            }
        }
    }
    values
}

#[cfg(test)]
mod tests {
    use base64::Engine as _;

    use super::*;

    #[test] // spec: ARCH-121
    fn emails_match_as_the_appendix_g_pattern_does() {
        let r = Redactor::default();
        for (text, want) in [
            ("a@b.test", "<redacted>"),
            ("a@b.test.x", "<redacted>.x"),
            ("x@y@z.test", "x@<redacted>"),
            ("no at-sign here", "no at-sign here"),
            ("a@b", "a@b"),
            ("react@18.3.1", "react@18.3.1"),
            (
                r#"{"m":"line\nme@x.example"}"#,
                r#"{"m":"line\n<redacted>"}"#,
            ),
            (r"probe\u0040mail.example", "<redacted>"),
            ("probe%40mail.example", "<redacted>"),
        ] {
            assert_eq!(r.text(text).0, want, "{text}");
        }
    }

    #[test] // spec: ARCH-121
    fn a_target_needs_its_slash_and_stands_alone() {
        let r = Redactor::default();
        for (text, want) in [
            (r"C:\x\LILITH-dev\logs", r"C:\x\LILITH-dev\logs"),
            ("LILITH/a", "<redacted>"),
            ("MyLILITH/a", "MyLILITH/a"),
            ("LILITH-/a", "LILITH-/a"),
            ("LILITH/", "LILITH/"),
            ("LILITH-dev%2Fgithub", "<redacted>"),
            (
                r#"{"t":"LILITH-dev/my token name"}"#,
                r#"{"t":"<redacted>"}"#,
            ),
            (
                r#"{"m":"saw \"LILITH-dev/a b\" here"}"#,
                r#"{"m":"saw \"<redacted>\" here"}"#,
            ),
        ] {
            assert_eq!(r.text(text).0, want, "{text}");
        }
    }

    /// The profile folder is a literal of 6 characters or more: it goes wherever it is, even
    /// where a longer folder name goes on after it (over-redaction is safe).
    #[test] // spec: ARCH-121
    fn profile_forms_parse_and_match_anywhere() {
        assert_eq!(
            ProfileForm::parse(r"C:\Users\Fake"),
            Some(ProfileForm {
                drive: Some(b'c'),
                parts: vec![vec!["Users".into()], vec!["Fake".into()]]
            })
        );
        assert_eq!(ProfileForm::parse(r"C:\"), None);
        let r = Redactor {
            profile_dir: Some(r"C:\Users\Fake\Ünï Name".into()),
            ..Redactor::default()
        };
        for (text, want) in [
            (
                r"D:\x and c:/users/fake/üNÏ name/y",
                r"D:\x and %USERPROFILE%/y",
            ),
            (r"C:\Users\Fake\Ünï Name2\x", r"%USERPROFILE%2\x"),
            (r"C:\Users\Fake\Ünï Name.old", r"%USERPROFILE%.old"),
            (r"in C:\Users\Fake\Ünï Name.", r"in %USERPROFILE%."),
            (r"C%3A%5CUsers%5CFake%5CÜnï%20Name%5Cx", r"%USERPROFILE%\\x"),
            (
                r#"{"p":"C:\\Users\\Fake\\\u00dcn\u00ef Name"}"#,
                r#"{"p":"%USERPROFILE%"}"#,
            ),
        ] {
            assert_eq!(r.text(text).0, want, "{text}");
        }
    }

    /// The 8.3 short form matches wherever it comes from, whether or not this volume makes
    /// 8.3 names.
    #[test] // spec: ARCH-121
    fn the_short_form_matches_as_the_long_one_does() {
        let r = Redactor {
            profile_dir: Some(r"C:\Users\Fake\Long Profile Name".into()),
            ..Redactor::default()
        };
        let compiled = r.compile_with(|_| None, |_| Some(r"C:\Users\Fake\LONGPR~1".to_string()));
        for text in [r"C:\Users\Fake\LONGPR~1\x", r"c:/users/fake/longpr~1/x"] {
            let (out, n) = compiled.text(text);
            assert_eq!(n, 1, "{text} -> {out}");
            assert!(out.starts_with("%USERPROFILE%"), "{out}");
        }
        // A literal of 6 characters or more goes even inside a longer name.
        assert_eq!(
            compiled.text(r"C:\Users\Fake\LONGPR~12"),
            ("%USERPROFILE%2".to_string(), 1)
        );
    }

    /// The profile folder is hidden in both its forms, whichever one the environment gives,
    /// and the account name is the long form's last part. Without an answer from Windows the
    /// form given is matched as it is.
    #[test] // spec: ARCH-121
    fn the_profile_is_hidden_in_both_forms_whichever_is_given() {
        const LONG: &str = r"C:\Users\Fake\Long Profile Name";
        const SHORT: &str = r"C:\Users\Fake\LONGPR~1";
        for given in [LONG, SHORT, r"\\?\C:\Users\Fake\LONGPR~1"] {
            let r = Redactor {
                profile_dir: Some(given.into()),
                ..Redactor::default()
            };
            let compiled = r.compile_with(|_| Some(LONG.into()), |_| Some(SHORT.into()));
            for text in [LONG, SHORT] {
                assert_eq!(
                    compiled.text(&format!(r"in {text}\x")),
                    (r"in %USERPROFILE%\x".to_string(), 1),
                    "{given} given, {text} in the text"
                );
            }
            for (text, want) in [
                ("saved by Long Profile Name", "saved by <user>"),
                ("saved by LONGPR~1", "saved by <user>"),
                (r"D:\backup\LONGPR~1\notes", r"D:\backup\<user>\notes"),
                (
                    "an ordinary long profile, LONGPR",
                    "an ordinary long profile, LONGPR",
                ),
            ] {
                assert_eq!(compiled.text(text).0, want, "{given} given");
            }
            let unanswered = r.compile_with(|_| None, |_| None);
            assert_eq!(
                unanswered.text(&format!(r"{given}\x")).0,
                r"%USERPROFILE%\x"
            );
        }
    }

    /// A `config_dir` on a local drive is hidden in both its forms, whichever one `suite.toml`
    /// gives; Windows is never asked about one on a network share, matched as given.
    #[test] // spec: ARCH-121
    fn a_config_dir_is_hidden_in_both_forms_whichever_is_given() {
        const LONG: &str = r"C:\Fake\Long Config Folder";
        const SHORT: &str = r"C:\Fake\LONGCO~1";
        const SHARE: &str = r"\\fake-server\share\Long Config Folder";
        for given in [LONG, SHORT] {
            let r = Redactor {
                names: vec![given.into(), SHARE.into()],
                ..Redactor::default()
            };
            let local = |dir: &str| assert!(!dir.contains("fake-server"), "asked about {dir}");
            let compiled = r.compile_with(
                |dir| {
                    local(dir);
                    Some(LONG.into())
                },
                |dir| {
                    local(dir);
                    Some(SHORT.into())
                },
            );
            for text in [LONG, SHORT, SHARE] {
                assert_eq!(
                    compiled.text(&format!(r"in {text}\x")),
                    (r"in <redacted>\x".to_string(), 1),
                    "{given} given, {text} in the text"
                );
            }
        }
    }

    /// A `config_dir` under the profile folder is hidden with each part of its path in either
    /// form, whichever forms are given; another folder beside it isn't.
    #[test] // spec: ARCH-121
    fn a_config_dir_under_the_profile_is_hidden_in_mixed_forms() {
        const PARTS: [[&str; 2]; 3] = [
            ["Long Profile Name", "LONGPR~1"],
            ["Middle Long Folder", "MIDDLE~1"],
            ["Deep Config Folder", "DEEPCO~1"],
        ];
        // The first `depth` parts, part `i` in its short form when bit `i` of `short` is set.
        let path = |depth: usize, short: usize| {
            (0..depth).fold(r"C:\Users\Fake".to_string(), |dir, i| {
                format!(r"{dir}\{}", PARTS[i][short >> i & 1])
            })
        };
        let depth = |dir: &str| dir.split('\\').count() - 3;
        for given in 0..8 {
            let r = Redactor {
                profile_dir: Some(path(1, given)),
                names: vec![path(3, given), path(3, 7 - given)],
                ..Redactor::default()
            };
            let compiled = r.compile_with(
                |dir| Some(path(depth(dir), 0)),
                |dir| Some(path(depth(dir), 7)),
            );
            for text in 0..8 {
                assert_eq!(
                    compiled.text(&format!(r"in {}\x", path(3, text))).0,
                    r"in <redacted>\x",
                    "{:?} given, {} in the text",
                    r.names,
                    path(3, text)
                );
                let beside = format!(r"in {}\Other", path(2, text));
                assert_eq!(
                    compiled.text(&beside).0,
                    format!(r"in %USERPROFILE%\{}\Other", PARTS[1][text >> 1 & 1]),
                );
            }
        }
    }

    #[test] // spec: ARCH-121
    fn sids_go_and_their_neighbours_stay() {
        let r = Redactor::default();
        for (text, want) in [
            (
                r"\\.\pipe\lilith-core-S-1-5-21-1111111111-2222222222-3333333333-1001-dev",
                r"\\.\pipe\lilith-core-<sid>-dev",
            ),
            (
                r"lilith-core-S-1-5-21-1000-2000-3000-1001-test-fea52dff",
                "lilith-core-<sid>-test-fea52dff",
            ),
            ("D:P(A;;GA;;;S-1-5-21-1-2-3-1001)", "D:P(A;;GA;;;<sid>)"),
            ("run as s-1-5-18.", "run as <sid>."),
            ("XS-1-5-18 and S-1 and S-1-5", "XS-1-5-18 and S-1 and S-1-5"),
        ] {
            assert_eq!(r.text(text).0, want, "{text}");
        }
    }

    #[test] // spec: ARCH-121
    fn open_payloads_and_known_tokens_go_anywhere() {
        let r = Redactor::default();
        // `C:\Users\Fake\me.png`, base64url.
        let payload =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(r"C:\Users\Fake\me.png");
        let (out, n) = r.text(&format!("launch lil-dev:open/{payload} now"));
        assert_eq!((out.as_str(), n), ("launch lil-dev:open/<redacted> now", 1));
        assert_eq!(r.text("see http://x/open/abc").1, 0, "only a lil scheme");
        let finding = "launch lil-dev:diagnostics/F-0a1b2c now";
        assert_eq!(r.text(finding), (finding.into(), 0), "no secret in it");
        let tokens = [
            format!("ghp_{}", "A1".repeat(18)),
            format!("gho_{}", "b2".repeat(18)),
            format!("github_pat_11{}", "C3_".repeat(10)),
            format!("hf_{}", "d4".repeat(15)),
            format!("sk-ant-api03-{}", "e5-".repeat(10)),
            format!("sk-proj-{}", "F6".repeat(12)),
            format!("AGE-SECRET-KEY-1{}", "G7".repeat(30)),
            format!(
                "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.{}",
                "h8".repeat(12)
            ),
            format!("AKIA{}", "J9".repeat(8)),
        ];
        for token in &tokens {
            for text in [
                format!("push failed with {token}."),
                format!(r#"{{"m":"{token}"}}"#),
                format!("github = \"{token}\"\n"),
            ] {
                let (out, n) = r.text(&text);
                assert!(!out.contains(token.as_str()), "{text} -> {out}");
                assert!(n >= 1, "{text}");
            }
        }
        assert_eq!(r.text("desk-top and task-list-of-many-words").1, 0);
    }

    /// Checkpoint A walkthrough (ODD-7): a well-known token with a long body goes even glued
    /// to an id (`j_sk-ant-…`); a short body glued to a word is an ordinary word.
    #[test] // spec: ARCH-121
    fn long_known_tokens_go_even_glued_to_a_word() {
        let r = Redactor::default();
        let tokens = [
            format!("sk-ant-api03-{}", "Kq7".repeat(11)),
            format!("ghp_{}", "A1".repeat(18)),
            format!("hf_{}", "d4".repeat(17)),
            format!(
                "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.{}",
                "h8".repeat(12)
            ),
        ];
        for token in &tokens {
            for text in [
                format!("There is no job \"j_{token}\" here."),
                format!("id-{token}"),
                format!("x{token}y"),
            ] {
                let (out, n) = r.text(&text);
                assert!(!out.contains(token.as_str()), "{text} -> {out}");
                assert_eq!(n, 1, "{text} -> {out}");
            }
        }
        // A long ordinary name glued to a prefix isn't a key either (review M-1): its body
        // doesn't look like a secret.
        let letters = "abcdefghijklmnopqrstuvwxyzabcdef";
        for text in [
            "the_disk-cleanup-of-old-files ran",
            "a whisk-and-bowl-kind-of-thing",
            "mask_ghp_short",
            "task-generate-character-portraits-batch-01",
            "risk-assessment-for-the-new-castle-level-two",
            "comfy.inventory · whisk-and-bowl-kind-of-thing-for-the-kitchen-scene · 3 s",
            "task-sdxl-v2-portraits-x4-upscale-batch-0003",
            "FAQ.installation-guide.for.windows11.and.later.html",
            &format!("graph_of_leaf_nodes_hf_{letters}"),
            &format!("level_ghp_{letters}{letters}"),
        ] {
            assert_eq!(r.text(text), (text.to_string(), 0), "{text}");
        }
    }

    /// Review I-2: [`known_tokens`] reads each body once, so its work grows linearly with the
    /// text however many prefixes a long word holds (it was quadratic: every `g`, `h`, `s`,
    /// `A`, `x` or `e` inside a word read the rest of the word again). Work is counted, never
    /// timed.
    #[test] // spec: ARCH-121
    fn known_tokens_cost_linear_work() {
        for unit in [
            "ghsAxe0123456789",
            "ask-",
            "ghp_",
            "ahf_",
            "eyJa",
            "xoxb-",
            "AKIAZ",
            "s",
            // A body read on across a cut (PR #53 re-audit).
            "eyJ.",
            "eyJ.\n",
            "eyJaaaaaaaaa.bbbbbbbb.c\u{7}",
            "sk-\n",
            "AKIA\n",
            "AIza",
            "AIza-a\n",
            "AQ.",
            "AQ.a\n",
            "xAQ.a-",
            "xsk-a\u{7}",
            "ghp_ab\nCDEFGHIJKLMNOPQRSTUVWXYZ",
        ] {
            let work = |n: usize| {
                let text = format!("x{}", unit.repeat(n));
                TOKEN_BYTES.with(|c| c.set(0));
                let mut cx = Cx::default();
                let _ = known_tokens(&text, &mut cx);
                (TOKEN_BYTES.with(std::cell::Cell::get), text.len())
            };
            let ((small, small_len), (large, large_len)) = (work(2_500), work(10_000));
            assert!(
                small <= small_len * 40,
                "{unit:?}: {small} bytes read for {small_len}"
            );
            assert!(
                large <= large_len * 40,
                "{unit:?}: {large} bytes read for {large_len} ({small} for {small_len})"
            );
        }
    }

    #[test] // spec: ARCH-121
    fn scrub_word_values_go_in_every_shape() {
        let r = Redactor::default();
        for (text, secret) in [
            (
                r#"{"m":"cfg { api_key: Some(\"sk-PROBE-A\") }"}"#,
                "PROBE-A",
            ),
            (r#"{"m":"token: Secret(\"PROBE-B\")"}"#, "PROBE-B"),
            (r#"{"m":"password: \\\"PROBE-X\\\""}"#, "PROBE-X"),
            ("run --api-key PROBE-G now", "PROBE-G"),
            (r#"["--password", "PROBE-H"]"#, "PROBE-H"),
            (r#"{"args":["--token","PROBE-I"]}"#, "PROBE-I"),
            (r#"{"m":"args [\"--token\", \"PROBE-J\"]"}"#, "PROBE-J"),
            (
                "args = [\"--listen\", \"--api-key\", \"PROBE-TOML-B\"]",
                "PROBE-TOML-B",
            ),
        ] {
            let (out, n) = r.text(text);
            assert!(!out.contains(secret), "{text} -> {out}");
            assert!(n >= 1, "{text}");
            if text.starts_with('{') || text.starts_with('[') {
                serde_json::from_str::<serde_json::Value>(&out)
                    .unwrap_or_else(|e| panic!("{e}: {text} -> {out}"));
            }
        }
        assert_eq!(r.text("--token --verbose").1, 0, "a flag is no value");
    }

    /// Checkpoint A ruling (the PR #49 carry): the work on runs of `\` grows linearly with the
    /// text. A key before a long run of `\` used to count the rest of the run again at every
    /// byte of it (quadratic: about 2.4 s for 160,000 in release); each scan now reads one run
    /// table per text, so four times the run is about four times the bytes read, never 16.
    #[test] // spec: ARCH-121
    fn runs_of_backslashes_after_a_key_cost_linear_work() {
        let r = Redactor::default();
        let work = |n: usize| {
            RUN_BYTES.with(|c| c.set(0));
            let text = format!("api_key={}", "\\".repeat(n));
            let (out, count) = r.text(&text);
            assert_eq!((out.as_str(), count), ("api_key=<redacted>", 1));
            RUN_BYTES.with(std::cell::Cell::get)
        };
        let (small, large) = (work(10_000), work(40_000));
        assert!(small >= 10_000, "{small}");
        assert!(
            large <= small * 5,
            "{small} bytes for 10,000, {large} for 40,000"
        );
    }

    /// The long, variable-length key formats of the PR #53 audit, with fake bodies.
    fn split_keys() -> Vec<(&'static str, String, String)> {
        // A fixed pseudo-random run of letters and digits (no real key).
        let fake = |len: usize, mut seed: u64| -> String {
            const SET: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
            (0..len)
                .map(|_| {
                    seed = seed
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1_442_695_040_888_963_407);
                    SET[usize::try_from(seed >> 33).unwrap() % SET.len()] as char
                })
                .collect()
        };
        vec![
            (
                "sk-ant",
                "sk-ant-".to_string(),
                format!("api03-{}", fake(89, 1)),
            ),
            ("sk-proj", "sk-proj-".to_string(), fake(120, 2)),
            ("sk", "sk-".to_string(), fake(48, 3)),
            (
                "github_pat",
                "github_pat_".to_string(),
                format!("11{}_{}", fake(22, 4), fake(59, 5)),
            ),
            (
                "xoxb",
                "xoxb-".to_string(),
                format!("2718281828-3141592653589-{}", fake(24, 6)),
            ),
        ]
    }

    /// The splitters of the PR #53 audit: a control character, a line break, a terminal control
    /// sequence and an invisible character.
    const SPLITTERS: [(&str, &str); 7] = [
        ("BEL", "\u{7}"),
        ("LF", "\n"),
        ("CRLF", "\r\n"),
        ("SGR", "\u{1b}[0m"),
        ("OSC8", "\u{1b}]8;;https://example.com/x\u{1b}\\"),
        ("ZWSP", "\u{200b}"),
        ("SHY", "\u{ad}"),
    ];

    /// Each key split at 1/2 and 3/4 of its body by each splitter: `(name, split key)`.
    fn split_cases() -> Vec<(String, String)> {
        let mut cases = Vec::new();
        for (format, prefix, body) in split_keys() {
            for (num, den) in [(1, 2), (3, 4)] {
                let at = body.len() * num / den;
                for (splitter, text) in SPLITTERS {
                    cases.push((
                        format!("{format} {num}/{den} {splitter}"),
                        format!("{prefix}{}{text}{}", &body[..at], &body[at..]),
                    ));
                }
            }
        }
        cases
    }

    /// The PR #53 audit: a long key split deep inside by one splitter loses its tail with its
    /// head, in a log line as it came and as JSON writes it (`\u0007`, `\n`, `\u001b[0m` …).
    #[test] // spec: ARCH-121
    fn a_key_split_by_one_splitter_goes_whole_in_a_log_line() {
        let r = Redactor::default();
        let mut leaks = Vec::new();
        for (name, key) in split_cases() {
            let raw = format!("upload failed: {key} end");
            let (out, _) = r.text(&raw);
            if out != "upload failed: <redacted> end" {
                leaks.push(format!("{name} raw: {out:?}"));
            }
            let line = serde_json::json!({"level": "ERROR", "message": raw}).to_string();
            let (out, _) = r.text(&line);
            let message = serde_json::from_str::<serde_json::Value>(&out)
                .map(|v| v["message"].as_str().unwrap_or_default().to_string())
                .unwrap_or_else(|e| format!("not JSON ({e}): {out}"));
            if message != "upload failed: <redacted> end" {
                leaks.push(format!("{name} json: {message:?}"));
            }
        }
        assert!(leaks.is_empty(), "{} leaks: {leaks:#?}", leaks.len());
    }

    /// The PR #53 audit's fix never takes ordinary words: after a placeholder, separated by a
    /// space, they stay.
    #[test] // spec: ARCH-121
    fn words_after_a_placeholder_and_a_space_stay() {
        let r = Redactor::default();
        for (_, prefix, body) in split_keys() {
            let text = format!("{prefix}{body} continues_here_ok and-more-words-here");
            assert_eq!(
                r.text(&text).0,
                "<redacted> continues_here_ok and-more-words-here",
                "{text}"
            );
        }
        assert_eq!(
            r.text("api_key=hunter2 then_ordinary_words").0,
            "api_key=<redacted> then_ordinary_words"
        );
    }

    /// A fixed pseudo-random run of `set`'s characters (no real key).
    fn fake_of(set: &[u8], len: usize, mut seed: u64) -> String {
        (0..len)
            .map(|_| {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                set[usize::try_from(seed >> 33).unwrap() % set.len()] as char
            })
            .collect()
    }

    /// The ten formats of the PR #53 re-audit and Google's two, each with a fake body of its usual length:
    /// `(name, the prefix rule 6 reads, body, the format's shortest body)`; for a JWT, where its
    /// shortest form ends (8 characters into its third part).
    fn cut_keys() -> Vec<(&'static str, &'static str, String, usize)> {
        const ALNUM: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
        const UPPER: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
        let fake = |len, seed| fake_of(ALNUM, len, seed);
        let header = "hbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.";
        vec![
            ("ghp", "ghp_", fake(36, 11), 20),
            (
                "github_pat",
                "github_pat_",
                format!("11{}_{}", fake(20, 12), fake(59, 13)),
                20,
            ),
            ("hf", "hf_", fake(34, 14), 20),
            ("sk-ant", "sk-ant-", format!("api03-{}", fake(89, 15)), 16),
            ("sk-proj", "sk-", format!("proj-{}", fake(120, 16)), 16),
            ("sk", "sk-", fake(48, 17), 16),
            (
                "xoxb",
                "xoxb-",
                format!("2718281828-3141592653589-{}", fake(24, 18)),
                10,
            ),
            ("AKIA", "AKIA", fake_of(UPPER, 16, 19), 16),
            ("AGE", "AGE-SECRET-KEY-1", fake_of(UPPER, 58, 20), 50),
            ("AIza", "AIza", fake(35, 22), 35),
            (
                "AQ",
                "AQ.",
                format!("{}.{}", fake(24, 23), fake(26, 24)),
                30,
            ),
            (
                "JWT",
                "eyJ",
                format!("{header}{}", fake(43, 21)),
                header.len() + 8,
            ),
        ]
    }

    /// `raw` redacted as it came, and the message of a JSON log line holding it, redacted.
    fn redacted_both_ways(r: &Redactor, raw: &str) -> [String; 2] {
        let line = serde_json::json!({"level": "ERROR", "message": raw}).to_string();
        let (out, _) = r.text(&line);
        let message = serde_json::from_str::<serde_json::Value>(&out)
            .map(|v| v["message"].as_str().unwrap_or_default().to_string())
            .unwrap_or_else(|e| format!("not JSON ({e}): {out}"));
        [r.text(raw).0, message]
    }

    /// The PR #53 re-audit: a key one splitter cuts before its format's shortest body loses
    /// both parts, the part after the splitter however short (all of an AKIA id's cuts), in a
    /// log line as it came and as JSON writes it, for each format.
    #[test] // spec: ARCH-121
    fn a_key_cut_before_its_shortest_body_goes_whole() {
        let r = Redactor::default();
        let mut leaks = Vec::new();
        let mut cases = 0;
        for (format, prefix, body, shortest) in cut_keys() {
            for at in 0..shortest {
                for (splitter, text) in [
                    ("LF", "\n"),
                    ("CRLF", "\r\n"),
                    ("BEL", "\u{7}"),
                    ("SGR", "\u{1b}[0m"),
                ] {
                    let raw = format!(
                        "upload failed: {prefix}{}{text}{} end",
                        &body[..at],
                        &body[at..]
                    );
                    for (form, out) in ["raw", "json"].iter().zip(redacted_both_ways(&r, &raw)) {
                        cases += 1;
                        if out != "upload failed: <redacted> end" {
                            leaks.push(format!("{format} at {at} {splitter} {form}: {out:?}"));
                        }
                    }
                }
            }
        }
        assert!(
            leaks.is_empty(),
            "{} of {cases} leak: {leaks:#?}",
            leaks.len()
        );
    }

    /// The PR #53 re-audit: two splitters in a row (`\n\n`, `\u0007\u0007`, written or raw) are
    /// one splitter, and so are U+FFFE and U+FFFF, deep inside a key and before its shortest
    /// body.
    #[test] // spec: ARCH-121
    fn two_splitters_in_a_row_or_a_noncharacter_are_one_splitter() {
        let r = Redactor::default();
        let deep = split_keys()
            .into_iter()
            .map(|(format, prefix, body)| (format, prefix.to_string(), body.len() / 2, body));
        let short = cut_keys()
            .into_iter()
            .map(|(format, prefix, body, shortest)| {
                (format, prefix.to_string(), shortest / 2, body)
            });
        let mut leaks = Vec::new();
        for (format, prefix, at, body) in deep.chain(short) {
            for (splitter, text) in [
                ("written LF LF", r"\n\n"),
                ("written CRLF CRLF", r"\r\n\r\n"),
                ("written BEL BEL", r"\u0007\u0007"),
                ("written ESC[0m ESC[0m", r"\u001b[0m\u001b[0m"),
                ("LF LF", "\n\n"),
                ("BEL BEL", "\u{7}\u{7}"),
                ("ESC[0m ESC[32m", "\u{1b}[0m\u{1b}[32m"),
                ("ESC[01;31m ESC[K", "\u{1b}[01;31m\u{1b}[K"),
                ("LF ZWSP", "\n\u{200b}"),
                ("ZWSP SHY", "\u{200b}\u{ad}"),
                ("U+FFFE", "\u{fffe}"),
                ("U+FFFF", "\u{ffff}"),
            ] {
                let raw = format!(
                    "upload failed: {prefix}{}{text}{} end",
                    &body[..at],
                    &body[at..]
                );
                for (form, out) in ["raw", "json"].iter().zip(redacted_both_ways(&r, &raw)) {
                    if out != "upload failed: <redacted> end" {
                        leaks.push(format!("{format} at {at} {splitter} {form}: {out:?}"));
                    }
                }
            }
        }
        assert!(leaks.is_empty(), "{} leaks: {leaks:#?}", leaks.len());
    }

    /// Checkpoint A ruling (the PR #49 carry): a `Debug` or tuple pair whose quoted first
    /// element holds a scrub word has its quoted second element redacted, escaped or not; the
    /// shapes Appendix G lists as known limits keep their value.
    #[test] // spec: ARCH-121
    fn a_tuple_pair_under_a_scrub_word_loses_its_value() {
        let r = Redactor::default();
        for (text, secret) in [
            (
                r#"env: [("API_KEY", "PROBE-T1"), ("PATH", "C:/bin")]"#,
                "PROBE-T1",
            ),
            (r#"("token" , 'PROBE-T2')"#, "PROBE-T2"),
            (r#"{"m":"env [(\"HF_TOKEN\", \"PROBE-T3\")]"}"#, "PROBE-T3"),
            (
                r#"{"m":"[(\\\"SECRET\\\", \\\"PROBE-T4\\\")]"}"#,
                "PROBE-T4",
            ),
        ] {
            let (out, n) = r.text(text);
            assert!(!out.contains(secret), "{text} -> {out}");
            assert_eq!(n, 1, "{text} -> {out}");
            if text.starts_with('{') {
                serde_json::from_str::<serde_json::Value>(&out)
                    .unwrap_or_else(|e| panic!("{e}: {text} -> {out}"));
            }
        }
        // Not under a scrub word, or not a pair: nothing changes. A key whose opening quote
        // is missing or another one isn't a pair's first element (review fix M-7).
        for text in [
            r#"( API_KEY", "listed")"#,
            r#"('API_KEY", "listed")"#,
            r#"(\\"API_KEY\", "listed")"#,
            r#"[("PATH", "C:/bin")]"#,
            r#"call("API_KEY")"#,
            r#"["API_KEY", "listed"]"#,
        ] {
            assert_eq!(r.text(text), (text.to_string(), 0), "{text}");
        }
        // Known limits (Appendix G): a value that isn't a quoted string stays.
        let limit = r#"("TOKEN", 42)"#;
        assert_eq!(r.text(limit), (limit.to_string(), 0));
    }

    /// A known literal of 6 characters or more goes wherever it is, inside a word and inside
    /// text with no spaces; a shorter one only as a whole word; a placeholder is never
    /// redacted again.
    #[test] // spec: ARCH-121
    fn known_literals_go_anywhere_and_short_ones_as_whole_words() {
        let r = Redactor {
            labels: vec!["Night Owl".into(), "Work".into()],
            profile_dir: Some(r"C:\Users\Fake\probeuser".into()),
            machine: Some("PROBEBOX-01".into()),
            machine_names: vec!["probebox-01-long-dns-name".into(), "PC07".into()],
            names: vec![r"D:\claude\night-owl-x".into()],
        };
        for (text, want) in [
            (
                r"night owl and Workspace and Work; probeuser on PROBEBOX-01\probeuser via probebox-01-long-dns-name.lan, D:\claude\night-owl-x",
                r"<redacted> and Workspace and <redacted>; <user> on <machine>\<user> via <machine>.lan, <redacted>",
            ),
            (
                "xprobeuserx and NightOwl and xNight Owlx",
                "x<user>x and NightOwl and x<redacted>x",
            ),
            (
                "用户probeuser登录 ユーザーPROBEBOX-01のPC",
                "用户<user>登录 ユーザー<machine>のPC",
            ),
            (
                "PC07 and PC07x and xPC07 and Workers",
                "<machine> and PC07x and xPC07 and Workers",
            ),
        ] {
            assert_eq!(r.text(text).0, want, "{text}");
        }
        // The test channel's account name is `profile`: it goes inside words, never inside a
        // placeholder.
        let r = Redactor {
            profile_dir: Some(r"C:\Users\Fake\profile".into()),
            ..Redactor::default()
        };
        assert_eq!(
            r.text(r"C:\Users\Fake\profile\x and hardware_profile, <redacted>")
                .0,
            r"%USERPROFILE%\x and hardware_<user>, <redacted>"
        );
    }

    /// `config_dir`, the labels and the profile folder match after normalising: `/` and `\`
    /// are the same, a run of them is one, and letter case is ignored.
    #[test] // spec: ARCH-121
    fn paths_and_labels_match_after_normalising() {
        let r = Redactor {
            labels: vec![r"Team/Night Owl".into()],
            names: vec![r"D:\claude\owl-dir".into()],
            ..Redactor::default()
        };
        for (text, secret) in [
            // `Debug` inside JSON, as `tracing::warn!(dir = ?path)` writes it.
            (
                r#"{"m":"cfg { dir: \"D:\\\\claude\\\\owl-dir\" }"}"#,
                "owl-dir",
            ),
            ("D:/claude/owl-dir/x", "owl-dir"),
            (r"d:\CLAUDE\\Owl-Dir", "owl-dir"),
            (r"D:\\\\claude//owl-dir", "owl-dir"),
            (r"team\night owl", "night owl"),
            (r#"{"m":"TEAM\\\\Night Owl"}"#, "night owl"),
        ] {
            let (out, n) = r.text(text);
            assert!(!out.to_lowercase().contains(secret), "{text} -> {out}");
            assert!(n >= 1, "{text} -> {out}");
            if text.starts_with('{') {
                serde_json::from_str::<serde_json::Value>(&out)
                    .unwrap_or_else(|e| panic!("{e}: {text} -> {out}"));
            }
        }
    }

    #[test] // spec: ARCH-121
    fn a_broken_suite_toml_loses_multi_line_values() {
        let r = Redactor::default();
        let doc = "x = = broken\napi_key = \"\"\"\nline-one-SECRET-1\nline-two-SECRET-2\n\"\"\"\nkept = 1\n[auth]\nlist = [\n  \"SECRET-3\",\n]\nother = 2\n";
        let (out, _) = r.toml(doc);
        for secret in ["SECRET-1", "SECRET-2", "SECRET-3"] {
            assert!(!out.contains(secret), "{out}");
        }
        assert!(out.contains("kept = 1"), "{out}");
    }

    /// An escape right before a value is a word boundary for every rule (one helper,
    /// [`starts_word`]): the `\n` kind, `\xXX`, `\uXXXX`, `\UXXXXXXXX`, `%XX` (decoded or not),
    /// `&#NN;` / `&#xHH;`, and a terminal control sequence, which is stripped, before each kind
    /// of value that needs a boundary (short literals, SIDs, tokens, targets and keys).
    #[test] // spec: ARCH-121
    fn an_escape_before_a_value_is_a_boundary_for_every_rule() {
        let r = Redactor {
            labels: vec!["Owl".into()],
            profile_dir: Some(r"C:\Users\Fake\abby".into()),
            machine: Some("PC07".into()),
            machine_names: Vec::new(),
            names: vec![r"D:\claude\owl-dir".into()],
        };
        let ghp = format!("ghp_{}", "A1".repeat(18));
        let values = [
            ("abby", "<user>"),
            ("PC07", "<machine>"),
            ("Owl", "<redacted>"),
            (r"D:\\claude\\owl-dir", "<redacted>"),
            ("S-1-5-21-1-2-3-1001", "<sid>"),
            (ghp.as_str(), "<redacted>"),
            ("LILITH-dev/github/agent-token", "<redacted>"),
            ("api_key=hunter2secret", "<redacted>"),
        ];
        // Each as it stands in a JSON string.
        let escapes = [
            r"\n",
            r"\t",
            r"\r",
            r"\u000a",
            r"\\n",
            r"\\0",
            r"\\v",
            r"\\e",
            r"\\a",
            r"\\x0a",
            r"\\U0000000A",
            "%0A",
            "%22",
            "%2C",
            "%3D",
            "&#10;",
            "&#x0a;",
            r"\u001b[32m",
            r"\u001b[0;1m",
            r"\\x1b[1m",
            r"\\u{1b}[0m",
            r"\\u001b[33m",
            r"\u001b]0;title\u0007",
        ];
        for (value, placeholder) in values {
            for escape in escapes {
                let text = format!(r#"{{"m":"first line{escape}{value} rest"}}"#);
                let (out, n) = r.text(&text);
                assert!(
                    !out.to_lowercase().contains(&value.to_lowercase()),
                    "{text} -> {out}"
                );
                assert!(n >= 1 && out.contains(placeholder), "{text} -> {out}");
                serde_json::from_str::<serde_json::Value>(&out)
                    .unwrap_or_else(|e| panic!("{e}: {text} -> {out}"));
            }
            // The raw escape byte, as a terminal writes it.
            let text = format!("first line\u{1b}[32m{value}\u{1b}[0m rest");
            let (out, _) = r.text(&text);
            assert!(
                out.contains(placeholder) && !out.contains('\u{1b}'),
                "{out}"
            );
        }
        // Still not inside a word.
        assert_eq!(r.text("xabby and abbys and PC07x and Owls").1, 0);
    }

    /// Terminal control sequences go, after a first redaction of the text as it came (so the
    /// strip never undoes what that caught) and before a second: CSI (`ESC [` … a final byte),
    /// OSC (`ESC ]` … BEL or `ESC \`, a written BEL only for a written `ESC` of its escape
    /// level, never `\a`) and, for a raw `ESC`, the real 2-byte sequences; nothing is put in
    /// their place.
    #[test] // spec: ARCH-121
    fn terminal_control_sequences_are_stripped_first() {
        let r = Redactor {
            labels: vec!["Night Owl".into()],
            profile_dir: Some(r"C:\Users\Fake\probeuser".into()),
            machine: Some("PROBEBOX-01".into()),
            ..Redactor::default()
        };
        let alice = Redactor {
            profile_dir: Some(r"C:\Users\Fake\alice".into()),
            names: vec![r"D:\claude\abc-dir".into()],
            ..Redactor::default()
        };
        let alexander = Redactor {
            profile_dir: Some(r"C:\Users\Fake\alexander".into()),
            ..Redactor::default()
        };
        let ghp = format!("ghp_{}", "Ab1".repeat(12));
        // An OSC whose body holds a path with `\a` in it ends at its real BEL, never at `\a`;
        // and a lone `ESC` takes no value's first character with it.
        for (redactor, text, want) in [
            (
                &alice,
                r#"{"m":"\u001b]0;C:\\Users\\Fake\\alice\\x\u0007 started"}"#.to_string(),
                r#"{"m":" started"}"#.to_string(),
            ),
            (
                &alice,
                "\u{1b}]0;C:\\Users\\Fake\\alice\\x\u{7} started".to_string(),
                " started".to_string(),
            ),
            (
                &alexander,
                "\u{1b}]0;C:\\Users\\Fake\\alexander\\run.bat\u{7}".to_string(),
                String::new(),
            ),
            (
                &alexander,
                r#"{"m":"\u001b]0;Admin: C:\\Users\\Fake\\alexander\u0007"}"#.to_string(),
                r#"{"m":""}"#.to_string(),
            ),
            (
                &alice,
                "\u{1b}]0;D:\\claude\\abc-dir\u{7}".to_string(),
                String::new(),
            ),
            (
                &alexander,
                "\u{1b}]0;C:\\Users\\Fake\\alexander".to_string(),
                "]0;%USERPROFILE%".to_string(),
            ),
            // No literal to catch the path first: `\a` is still no BEL, and a written BEL of
            // another escape level (`\\x07`, a backslash and `x07`) ends nothing.
            (&r, "\u{1b}]0;D:\\art\u{7}ok".to_string(), "ok".to_string()),
            (
                &r,
                r#"{"m":"\u001b]0;D:\\x07dir\u0007ok"}"#.to_string(),
                r#"{"m":"ok"}"#.to_string(),
            ),
            // A bare value coloured with a multi-parameter SGR (`\033[1;32m`, as custom nodes
            // print): the first round's word steps over the whole sequence, never stopping at
            // its `;`.
            (
                &r,
                "api_key=\u{1b}[1;32mhunter2secret\u{1b}[0m".to_string(),
                "api_key=<redacted>".to_string(),
            ),
            (
                &r,
                "api_key=\u{1b}[0;32mhunter2secret\u{1b}[0m".to_string(),
                "api_key=<redacted>".to_string(),
            ),
            (
                &r,
                "password=\u{1b}[38;5;208mhunter2secret\u{1b}[0m".to_string(),
                "password=<redacted>".to_string(),
            ),
            (
                &r,
                "API key: \u{1b}[1;32mhunter2secret\u{1b}[0m".to_string(),
                "API key: <redacted>".to_string(),
            ),
            (
                &r,
                "token: \u{1b}[1;32mhunter2secret\u{1b}[0m".to_string(),
                "token: <redacted>".to_string(),
            ),
            (
                &r,
                r#"{"m":"api_key=\u001b[1;32mhunter2secret\u001b[0m"}"#.to_string(),
                r#"{"m":"api_key=<redacted>"}"#.to_string(),
            ),
            (
                &r,
                r"'api_key=\x1b[1;32mhunter2secret\x1b[0m'".to_string(),
                "'api_key=<redacted>'".to_string(),
            ),
            (
                &r,
                "Authorization: Bearer \u{1b}[1;32mhunter2secret".to_string(),
                "Authorization: <redacted>".to_string(),
            ),
            (
                &r,
                "--api-key \u{1b}[1;32mhunter2secret".to_string(),
                "--api-key <redacted>".to_string(),
            ),
            (
                &r,
                format!("token=\u{1b}[1;32m{ghp}"),
                "token=<redacted>".to_string(),
            ),
            (
                &r,
                format!(r#"{{"m":"token=\u001b[1;32m{ghp}"}}"#),
                r#"{"m":"token=<redacted>"}"#.to_string(),
            ),
            (
                &r,
                "cred LILITH-dev/\u{1b}[1;32mgithub-token".to_string(),
                "cred <redacted>".to_string(),
            ),
            (&r, "\u{1b}probeuser".to_string(), "<user>".to_string()),
            (
                &r,
                "\u{1b}S-1-5-21-111-222-333-1001".to_string(),
                "<sid>".to_string(),
            ),
            (
                &r,
                format!(r#"{{"m":"\u001b{ghp}"}}"#),
                r#"{"m":"\u001b<redacted>"}"#.to_string(),
            ),
            (&r, format!("\u{1b}[32{ghp}"), "<redacted>".to_string()),
            // A raw `ESC` before an escaped quote: the word stops at the quote, which keeps its
            // backslash (the first round steps over no `ESC \`).
            (
                &r,
                "\"{\\\"m\\\":\\\"api_key=\u{1b}\\\"}\"".to_string(),
                "\"{\\\"m\\\":\\\"api_key=<redacted>\\\"}\"".to_string(),
            ),
            (
                &r,
                "cred LILITH-dev/\u{1b}\\\"x".to_string(),
                "cred <redacted>\\\"x".to_string(),
            ),
            // A value that starts with plain SGRs is parsed after them: quoted, braced or bare.
            (
                &r,
                "api_key=\u{1b}[32m\"hunter2secret\"".to_string(),
                "api_key=\"<redacted>\"".to_string(),
            ),
            (
                &r,
                "api_key=\u{1b}[1m\u{1b}[1;32m'hunter2secret x'".to_string(),
                "api_key='<redacted>'".to_string(),
            ),
            (
                &r,
                r#"{"m":"api_key=\u001b[32m\"hunter2secret x\" next"}"#.to_string(),
                r#"{"m":"api_key=\"<redacted>\" next"}"#.to_string(),
            ),
            (
                &r,
                "api_key=\u{1b}[1;32m{\"a\":\"hunter2secret\"} next".to_string(),
                "api_key=<redacted> next".to_string(),
            ),
        ] {
            let (out, _) = redactor.text(&text);
            assert_eq!(out, want, "{text}");
        }
        // Only a plain SGR (`ESC [`, `0-9 ; :`, then `m`) is stepped over: any other sequence,
        // cut or odd, ends the word where it stopped before, so the key after it keeps its rule.
        for text in [
            "api_key=\u{1b}[32 password=\"hunter2secret x\"",
            "api_key=\u{1b}[1;32 password=\"hunter2secret x\"",
            "api_key=\u{1b}[ password=\"hunter2secret x\"",
            "api_key=\u{1b}[1&password=\"hunter2secret x\"",
            "api_key=\u{1b}[1,password=\"hunter2secret x\"",
            "api_key=\u{1b}[1)password=\"hunter2secret x\"",
            "api_key=\u{1b}[1'password=\"hunter2secret x\"",
            "api_key=\u{1b}[1;password=\"hunter2secret x\"",
            "api_key=\u{1b}[1]password=\"hunter2secret x\"",
            "{api_key=\u{1b}[1}password=\"hunter2secret x\"",
            "api_key=\u{1b}[1;password={\"a\":\"hunter2secret\"}",
            "token: \u{1b}[32 password=\"hunter2secret x\"",
            "--api-key \u{1b}[32 password=\"hunter2secret x\"",
            r#"api_key=\u001b[32 password=\"hunter2secret x\""#,
            "cred LILITH-dev/\u{1b}[1;password=\"hunter2secret x\"",
        ] {
            let (out, n) = r.text(text);
            assert!(!out.contains("hunter2secret") && n >= 2, "{text} -> {out}");
        }
        for (text, want) in [
            (
                r#"{"m":"\u001b[3mtoken\u001b[0m\u001b[2m=\u001b[0mhunter2secret"}"#,
                r#"{"m":"token=<redacted>"}"#,
            ),
            (
                r#"{"m":"\u001b[1mS-1-5-21-111-222-333-1001\u001b[0m"}"#,
                r#"{"m":"<sid>"}"#,
            ),
            (
                r#"{"m":"\u001b[32mprobeuser@PROBEBOX-01\u001b[0m:~$ ls"}"#,
                r#"{"m":"<user>@<machine>:~$ ls"}"#,
            ),
            (
                r#"{"m":"\u001b[1mNight Owl\u001b[0m"}"#,
                r#"{"m":"<redacted>"}"#,
            ),
            (
                r#"{"m":"\u001b[0mLILITH-dev/github-token"}"#,
                r#"{"m":"<redacted>"}"#,
            ),
            (
                r#"{"m":"see \u001b]8;;file:///C:/Users/Fake/probeuser/x.png\u001b\\here\u001b]8;;\u001b\\ now"}"#,
                r#"{"m":"see here now"}"#,
            ),
            (
                r#"{"m":"\u001b]0;C:\\Users\\Fake\\probeuser\u0007title"}"#,
                r#"{"m":"title"}"#,
            ),
            (
                r#"{"m":"a\u001b[1mb and c \u001b[1md"}"#,
                r#"{"m":"ab and c d"}"#,
            ),
            // A written `ESC` that no CSI follows is no `ESC`.
            (
                r#"{"m":"\u001b7saved\u001b8 \u001b(Bset"}"#,
                r#"{"m":"\u001b7saved\u001b8 \u001b(Bset"}"#,
            ),
            // A raw one: the real 2-byte sequences go; before any other byte, the `ESC` alone.
            ("\u{1b}7saved\u{1b}8 \u{1b}(Bset \u{1b}cx", "saved (Bset x"),
            (
                r#"{"m":"\\u{1b}[32mok\\x1b[0m \\u001b[1mfine"}"#,
                r#"{"m":"ok fine"}"#,
            ),
            ("\u{1b}[31mred\u{1b}[0m text", "red text"),
        ] {
            let (out, _) = r.text(text);
            assert_eq!(out, want, "{text}");
            if text.starts_with('{') {
                serde_json::from_str::<serde_json::Value>(&out)
                    .unwrap_or_else(|e| panic!("{e}: {text} -> {out}"));
            }
        }
    }

    /// A colour code inside a value is removed with nothing in its place, so the value is
    /// joined again and goes (as `grep --color` highlights part of a path); where one stood is
    /// still a word boundary.
    #[test] // spec: ARCH-121
    fn a_value_split_by_a_colour_code_is_joined_again() {
        use base64::Engine as _;
        let r = Redactor {
            profile_dir: Some(r"C:\Users\Fake\probeuser".into()),
            machine: Some("PROBEBOX-01".into()),
            names: vec![r"D:\claude\owl-dir".into()],
            ..Redactor::default()
        };
        let ab = "Ab1".repeat(12);
        let payload =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(r"C:\Users\Fake\x\y.png");
        for (text, want) in [
            (
                r"C:\Users\Fake\probe\u001b[0muser\x".to_string(),
                r"%USERPROFILE%\x",
            ),
            (
                "C:\\Users\\Fake\\\u{1b}[01;31m\u{1b}[Kprobe\u{1b}[m\u{1b}[Kuser\\x".to_string(),
                r"%USERPROFILE%\x",
            ),
            (r"PROBE\u001b[1mBOX-01".to_string(), "<machine>"),
            (r"D:\claude\ow\u001b[0ml-dir".to_string(), "<redacted>"),
            (format!(r"ghp_Ab1\u001b[0m{ab}"), "<redacted>"),
            (
                "pass\u{1b}[0mword=hunter2secret".to_string(),
                "password=<redacted>",
            ),
            (
                format!("lil:op\u{1b}[0men/{payload}"),
                "lil:open/<redacted>",
            ),
            // Where one stood still starts a word.
            ("x\u{1b}[1mS-1-5-21-1-2-3-4 y".to_string(), "x<sid> y"),
        ] {
            assert_eq!(r.text(&text).0, want, "{text}");
        }
    }

    /// `\e`, `\033`, `%1B` and `&#27;` are an `ESC` only with a whole CSI after them; then the
    /// sequence goes and what follows starts a word. Elsewhere (a path, `\e7`) they stay.
    #[test] // spec: ARCH-121
    fn source_spellings_of_esc_go_only_before_a_csi() {
        use base64::Engine as _;
        let r = Redactor {
            profile_dir: Some(r"C:\Users\Fake\probe".into()),
            machine: Some("PCBOX".into()),
            ..Redactor::default()
        };
        let ghp = format!("ghp_{}", "Ab1".repeat(12));
        let payload =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(r"C:\Users\Fake\x\y.png");
        for (text, want) in [
            (format!(r"\e[32m{ghp}"), "<redacted>".to_string()),
            (format!(r"\033[32m{ghp}"), "<redacted>".to_string()),
            (format!("%1B[1m{ghp}"), "<redacted>".to_string()),
            (
                "%1B[1mS-1-5-21-111-222-333-1001".to_string(),
                "<sid>".to_string(),
            ),
            (
                "&#27;[1mS-1-5-21-111-222-333-1001".to_string(),
                "<sid>".to_string(),
            ),
            (
                format!("%1B[0mlil:open/{payload}"),
                "lil:open/<redacted>".to_string(),
            ),
            (r"\e[1mprobe".to_string(), "<user>".to_string()),
            (r"\033[1mprobe".to_string(), "<user>".to_string()),
            ("%1B[1mprobe".to_string(), "<user>".to_string()),
            ("&#27;[1mprobe".to_string(), "<user>".to_string()),
            (r"\e[1mPCBOX".to_string(), "<machine>".to_string()),
            // No CSI after them: untouched.
            (
                r"D:\eve\x and \e7 and \033x and %1Bz".to_string(),
                r"D:\eve\x and \e7 and \033x and %1Bz".to_string(),
            ),
        ] {
            assert_eq!(r.text(&text).0, want, "{text}");
        }
        let eve = Redactor {
            profile_dir: Some(r"C:\Users\Fake\eve".into()),
            ..Redactor::default()
        };
        assert_eq!(eve.text(r"C:\Users\Fake\eve\x").0, r"%USERPROFILE%\x");
    }

    /// A path literal matches without its trailing separator or its `\\?\` (`\\?\UNC\`) prefix.
    #[test] // spec: ARCH-121
    fn path_literals_match_without_a_trailing_separator_or_a_verbatim_prefix() {
        for (name, text) in [
            (r"D:\claude\owl-dir\", r"open D:\claude\owl-dir now"),
            (r"D:/claude/owl-dir//", r"open D:\\claude\\owl-dir now"),
            (r"\\?\D:\claude\owl-dir", r"open D:/claude/owl-dir/x now"),
            (r"\\?\UNC\srv\share\owl", r"open \\srv\share\owl\x now"),
        ] {
            let r = Redactor {
                names: vec![name.into()],
                ..Redactor::default()
            };
            let (out, n) = r.text(text);
            assert!(
                out.starts_with("open <redacted>") && n == 1,
                "{name}: {text} -> {out}"
            );
        }
    }

    /// A Deny token with escaped `/`, and an `open/` payload holding the percent escapes
    /// base64 uses (`%2B`, `%2F`, `%3D`), go as the plain forms do; so does a key's value after
    /// `%3D`.
    #[test] // spec: ARCH-121, APP-020
    fn escaped_deny_tokens_and_percent_encoded_payloads_go() {
        let r = Redactor::default();
        let token = "c0ffee".repeat(5) + "ab";
        for (text, secret) in [
            (
                format!(r#"{{"u":"lil-dev:deny\/cf_0123456789abcdef\/{token}"}}"#),
                token.as_str(),
            ),
            (
                format!(r#"{{"u":"lil-dev:deny\\\/cf_0123456789abcdef\\\/{token}"}}"#),
                token.as_str(),
            ),
            (
                "lil:open/QzpcVXNlcnNc%2BcHJvYmV1c2VyXFBpY3R1cmVz".to_string(),
                "cHJvYmV1",
            ),
            ("lil:open/QzpcVXNl%2fcHJv%3D%3D x".to_string(), "cHJv"),
            ("api_key%3Dhunter2secret".to_string(), "hunter2secret"),
            (
                "next=%2Fcb%3Ftoken%3Dhunter2secret".to_string(),
                "hunter2secret",
            ),
        ] {
            let (out, n) = r.text(&text);
            assert!(!out.contains(secret), "{text} -> {out}");
            assert!(n >= 1, "{text}");
            if text.starts_with('{') {
                serde_json::from_str::<serde_json::Value>(&out)
                    .unwrap_or_else(|e| panic!("{e}: {text} -> {out}"));
            }
        }
    }

    #[test] // spec: ARCH-121
    fn a_sid_goes_whatever_follows_it() {
        let r = Redactor::default();
        for (text, want) in [
            ("O:S-1-5-21-1-2-3-1001G:SY", "O:<sid>G:SY"),
            ("S-1-5-21-1-2-3-1001x", "<sid>x"),
            ("pipe-S-1-5-18-dev", "pipe-<sid>-dev"),
        ] {
            assert_eq!(r.text(text).0, want, "{text}");
        }
    }

    #[test] // spec: ARCH-121, APP-020
    fn an_open_payload_goes_whether_it_decodes_or_not() {
        let r = Redactor::default();
        for (text, want) in [
            // Truncated to 1 mod 4: it no longer decodes.
            (
                "lil:open/QzpcVXNlcnNccHJvYmV1c2VyXFBpY3R1cm",
                "lil:open/<redacted>",
            ),
            ("lil:open/QzpcVXNl…", "lil:open/<redacted>…"),
            ("lil://open/QzpcVXNl", "lil://open/<redacted>"),
            (
                r#"{"u":"lil-dev:open\/QzpcVXNl"}"#,
                r#"{"u":"lil-dev:open\/<redacted>"}"#,
            ),
            ("LIL-TEST-x1:OPEN/ab+cd/ef==", "LIL-TEST-x1:OPEN/<redacted>"),
            (
                r#"{"u":"lil:open/ab+c\/d=="}"#,
                r#"{"u":"lil:open/<redacted>"}"#,
            ),
            (
                "http://x/open/abc and file:open/x",
                "http://x/open/abc and file:open/x",
            ),
        ] {
            assert_eq!(r.text(text).0, want, "{text}");
        }
    }

    /// Each pass decodes one more level, up to [`MAX_PASSES`]: a value encoded twice goes.
    #[test] // spec: ARCH-121
    fn a_value_encoded_two_levels_deep_goes() {
        let r = Redactor {
            profile_dir: Some(r"C:\Users\Fake\probeuser".into()),
            ..Redactor::default()
        };
        for (text, secret) in [
            ("probe%2540mail.example", "probe"),
            (
                r"C%253A%255CUsers%255CFake%255Cprobeuser%255Cx",
                "probeuser",
            ),
            ("J%C3%BCrgen probe%2540mail.example", "probe"),
            (r#"{"a":"{\"b\":\"probe\\u0040mail.example\"}"}"#, "probe"),
            ("probe&#64;mail.example", "probe"),
            (r"lil:open%252FQzpcVXNl", "QzpcVXNl"),
        ] {
            let (out, n) = r.text(text);
            assert!(!out.contains(secret), "{text} -> {out}");
            assert!(n >= 1, "{text}");
        }
        assert!(r.text("J%C3%BCrgen").0.contains("Jürgen"));
    }

    #[test] // spec: ARCH-121
    fn a_toml_multi_line_string_in_log_text_goes_whole() {
        let r = Redactor::default();
        for (text, secret) in [
            ("api_key = '''PRB-8''' and on", "PRB-8"),
            ("api_key = \"\"\"PRB-9\nnext\"\"\" and on", "PRB-9"),
            (r#"{"m":"api_key = \"\"\"PRB-10\"\"\" end"}"#, "PRB-10"),
            ("api_key = '''PRB-11 never closed", "PRB-11"),
        ] {
            let (out, _) = r.text(text);
            assert!(!out.contains(secret), "{text} -> {out}");
        }
        assert!(
            r.text("api_key = '''PRB-8''' and on")
                .0
                .ends_with(" and on")
        );
        // Never closed: only to the end of its own line, never the rest of the entry.
        let entry = "{\n  \"prompt\": \"api_key = '''PRB-12\",\n  \"untrusted\": true\n}";
        let (out, _) = r.text(entry);
        assert!(!out.contains("PRB-12"), "{out}");
        assert!(out.ends_with("\n  \"untrusted\": true\n}"), "{out}");
        let (out, _) = r.text("api_key = \"\"\"PRB-13\nkept = 2");
        assert_eq!(out, "api_key = \"\"\"<redacted>\"\"\"\nkept = 2");
    }

    /// The marked pass (PDF-R17) makes the plain pass's text, for every rule, for `suite.toml`
    /// as TOML and line by line, and over the scrub vectors and the split keys; each of its
    /// replacements has a kind and marks a placeholder, and the counts per kind add up to the
    /// plain pass's count. (Every other test of this module checks the same through
    /// [`Compiled::text`] and [`Compiled::toml`].)
    #[test] // spec: QA-121
    fn marked_pass_matches_the_plain_pass() {
        let r = Redactor {
            labels: vec!["Sample Label".into()],
            profile_dir: Some(r"C:\Users\Fake\Sample Name".into()),
            machine: Some("SAMPLE-PC".into()),
            machine_names: vec!["sample-pc.example.test".into()],
            names: vec![r"D:\claude\sample-dir".into()],
        }
        .compile_with(
            |_| None,
            |dir| {
                dir.ends_with("Sample Name")
                    .then(|| r"C:\Users\Fake\SAMPLE~1".into())
            },
        );
        let ghp = format!("ghp_{}", "A1".repeat(18));
        let mut corpus: Vec<String> = vec![
            "Sample Label wrote to C:\\Users\\Fake\\Sample Name\\x.txt as Sample Name".into(),
            r"C:\Users\Fake\SAMPLE~1\AppData and S-1-5-21-1-2-3-1001 on SAMPLE-PC".into(),
            "lil://open/c2VjcmV0 and lil:deny/cf_0123456789abcdef/0123456789abcdef0123456789abcdef"
                .into(),
            format!("token {ghp} for LILITH/sample-target and someone@example.test"),
            "api_key=\"value\" --password hunter2 Authorization: Bearer abc def".into(),
            "%5CUsers%5CFake%5CSample%20Name and \\u0040 \\u005cUsers\\u005cFake\\u005cSample Name"
                .into(),
            format!(
                "\u{1b}[31m{}\u{1b}[0m{} at sample-pc.example.test",
                &ghp[..20],
                &ghp[20..]
            ),
            r#"{"m":"C:\\Users\\Fake\\Sample Name\\D:\\claude\\sample-dir\\a.json","key":"x"}"#
                .into(),
            "nothing to redact here".into(),
        ];
        corpus.extend(split_cases().into_iter().map(|(_, text)| text));
        let vectors: serde_json::Value = serde_json::from_str(include_str!(
            "../../lil-notes/tests/data/scrub-vectors.json"
        ))
        .unwrap();
        for case in vectors["cases"].as_array().unwrap() {
            corpus.push(case[0].as_str().unwrap().to_string());
        }
        let mut kinds = std::collections::BTreeSet::new();
        for s in &corpus {
            let (plain, n) = r.text(s);
            let (marked, marks) = r.marked(s, Vec::new());
            assert_eq!(marked, plain, "{s:?}");
            let mut counts = std::collections::BTreeMap::<&str, u32>::new();
            for m in &marks {
                *counts.entry(m.kind).or_default() += 1;
                kinds.insert(m.kind);
            }
            assert_eq!(counts.values().sum::<u32>(), n, "{s:?}: {counts:?}");
        }
        for k in [
            kind::NAME,
            kind::PROFILE,
            kind::SID,
            kind::LINK,
            kind::TOKEN,
            kind::SECRET,
            kind::CREDENTIAL,
            kind::EMAIL,
            kind::USER,
            kind::MACHINE,
            kind::KEY,
        ] {
            assert!(kinds.contains(k), "no {k} in the corpus: {kinds:?}");
        }
        // suite.toml, as TOML and broken: the TOML pass's values are marked as the rules' are.
        let docs = [
            "[[claude_code.profiles]]\nid = \"p1\"\nlabel = \"Sample Label\"\nconfig_dir = 'D:\\claude\\sample-dir'\n[auth]\ntoken = \"t\"\n[x]\napi_key = \"<redacted>\"\nother = { password = \"p\", n = 1 }\n# Sample Name wrote this\n",
            "x = = broken\n[claude_code.profiles]\nlabel = \"Sample Label\"\napi_key = \"\"\"\nline\n\"\"\"\nkept = 1\n",
        ];
        for doc in docs {
            let (plain, n) = r.toml(doc);
            let (marked, marks) = r.toml_marked(doc).unwrap();
            assert_eq!(marked, plain, "{doc:?}");
            assert_eq!(marks.len(), n as usize, "{doc:?}: {marks:?}");
            assert!(marks.iter().any(|m| m.kind == kind::NAME), "{marks:?}");
            assert!(marks.iter().any(|m| m.kind == kind::KEY), "{marks:?}");
            for m in &marks {
                assert!(
                    plain[m.start..m.start + m.len].contains(REDACTED)
                        || PLACEHOLDERS
                            .iter()
                            .any(|p| plain[m.start..m.start + m.len].contains(p)),
                    "{m:?} in {plain}"
                );
            }
        }
    }

    /// Each replacement of the marked pass spans its placeholder exactly, in bytes of the text
    /// it returns, with its kind, after text of more than one byte a character.
    #[test] // spec: QA-121
    fn removed_spans_are_marked_in_place() {
        let r = Redactor {
            labels: Vec::new(),
            profile_dir: Some(r"C:\Users\Fake\Sample Name".into()),
            machine: Some("SAMPLE-PC".into()),
            machine_names: Vec::new(),
            names: Vec::new(),
        }
        .compile_with(|_| None, |_| None);
        let s = "é C:\\Users\\Fake\\Sample Name\\a.txt — someone@example.test on SAMPLE-PC";
        let (text, marks) = r.marked(s, Vec::new());
        assert_eq!(text, "é %USERPROFILE%\\a.txt — <redacted> on <machine>");
        let shown: Vec<(&str, &str)> = marks
            .iter()
            .map(|m| (m.kind, &text[m.start..m.start + m.len]))
            .collect();
        assert_eq!(
            shown,
            [
                (kind::PROFILE, "%USERPROFILE%"),
                (kind::EMAIL, "<redacted>"),
                (kind::MACHINE, "<machine>"),
            ]
        );
        // Marks made before the pass move with its edits.
        let before = vec![Removed {
            kind: kind::PATH,
            start: s.len() - 9,
            len: 9,
        }];
        let (_, marks) = r.marked(s, before);
        assert_eq!(marks.len(), 4, "{marks:?}");
        assert!(
            marks
                .iter()
                .any(|m| m.kind == kind::PATH && &text[m.start..m.start + m.len] == "<machine>"),
            "{marks:?}"
        );
    }

    /// Marks move with the edits after them, and one an edit takes in spans its replacement.
    #[test] // spec: QA-121
    fn marks_move_with_the_edits() {
        let mut marks = [
            Removed {
                kind: kind::KEY,
                start: 2,
                len: 3,
            },
            Removed {
                kind: kind::PATH,
                start: 10,
                len: 2,
            },
            Removed {
                kind: kind::USER,
                start: 20,
                len: 0,
            },
        ];
        // 0..1 becomes 4 bytes; 9..14 (the second mark inside) becomes 1 byte.
        move_marks(&mut marks, &[(0, 1, 4), (9, 14, 1)]);
        assert_eq!((marks[0].start, marks[0].len), (5, 3));
        assert_eq!((marks[1].start, marks[1].len), (12, 1));
        assert_eq!((marks[2].start, marks[2].len), (19, 0));
    }
}

/// The vectors `lil-notes`' scrub checks too (a note's capture, Task 8 of plan 4e): both must make
/// the same text of each, so the two copies of ARCH-121's rules can't drift.
#[cfg(test)]
mod shared_vectors {
    use super::Redactor;

    const VECTORS: &str = include_str!("../../lil-notes/tests/data/scrub-vectors.json");

    #[test] // spec: ARCH-121
    fn the_bundle_matches_the_note_scrub_vectors() {
        let v: serde_json::Value = serde_json::from_str(VECTORS).unwrap();
        let list = |key: &str| -> Vec<String> {
            v[key]
                .as_array()
                .unwrap()
                .iter()
                .map(|n| n.as_str().unwrap().to_string())
                .collect()
        };
        let names = list("machine_names");
        let redactor = Redactor {
            labels: list("labels"),
            profile_dir: v["profile_dir"].as_str().map(str::to_string),
            machine: names.first().cloned(),
            machine_names: names[1..].to_vec(),
            names: list("names"),
        };
        let compiled = redactor.compile_with(|_| None, |_| None);
        let cases = v["cases"].as_array().unwrap();
        assert!(cases.len() >= 20, "{}", cases.len());
        for case in cases {
            let (input, want) = (case[0].as_str().unwrap(), case[1].as_str().unwrap());
            assert_eq!(compiled.text(input).0, want, "{input:?}");
        }
    }
}
