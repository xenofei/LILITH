//! Privacy scan: nothing personal in repository files, paths or commits (QA-086, rulings R30,
//! R32, R33, R34, R35 and R37).
//!
//! The suite's repository is public, so every tracked file, every path and every commit is
//! public. `lil dev privacy-scan` looks for three things:
//!
//! 1. **User-profile paths.** A single-letter drive (`X:`, also after `\\?\` or `file:///`),
//!    the `/x/` form, or a UNC admin share (`\\host\x$`), then `Users` (any case), then one or
//!    more separators, then a non-empty name segment (the run of characters up to the next
//!    quote, backtick, separator or whitespace). The segment is fine when it is an allowlisted
//!    placeholder (ruling R30: `%USERPROFILE%`, `<user>`, `<name>`, `Fake`, `runneradmin`,
//!    `Public`, `Default`, compared without regard to case and ignoring trailing punctuation) or
//!    holds no letter or digit (`*`, `...`). URL paths (`/v1/users/me`) have no drive and don't
//!    match; a `/x/` form inside a web URL (`https://host/v/users/me`) is ignored too, but not
//!    inside a `file://` URL.
//! 2. **E-mail addresses.** Every `<local>@<domain>` address (non-ASCII local parts included)
//!    except GitHub no-reply addresses (`*@users.noreply.github.com`, `noreply@github.com`),
//!    `noreply@anthropic.com`, the `git@github.com` remote, the reserved test domains
//!    (`*.invalid`, `*.example`, `*.test`, `example.com`, `example.org`, `example.net` and their
//!    subdomains), URL userinfo (`scheme://user[:password]@host`, unless another `@` follows the
//!    host) and the scp-style remote form `user@github.com:path`. High-DPI asset names
//!    (`<name>@2x.png`) are file names, not addresses. Commit and tag identities are stricter
//!    (see [`Mode::Commits`]).
//! 3. **The private denylist**: case-insensitive literal strings, one per line (blank lines
//!    and `#` lines are ignored). Unicode format characters (zero-width spaces and the like) are
//!    dropped from both sides before matching. It comes from the first of these that is there
//!    ([`load_denylist`]): the [`names::DENYLIST_ENV`] environment variable (CI, from an Actions
//!    secret) and `%USERPROFILE%\<home>\privacy-denylist.txt`. The variable counts only when it
//!    is set and not blank; the file counts when it exists.
//!    The first source found is the denylist: one with text but no entries (only comments) is
//!    refused, not skipped. A missing or empty denylist is a refusal, never an empty pass.
//!
//! 4. **Names in recorded fixtures** (QA-067): in a text file under [`RECORDED_FIXTURES`], a
//!    model or LoRA file name (a name ending in one of [`MODEL_EXTENSIONS`]) or a custom-node
//!    name (the name after `custom_nodes/`, `custom_nodes\` or `custom_nodes.`) that isn't on
//!    the fixtures' allow-list, [`FIXTURE_ALLOW_LIST`] (read at the scanned commit; none there
//!    is an empty list), is a finding. A name runs back to the nearest quote, backtick, path
//!    separator, `:`, `=`, `,`, `;`, `<`, `>` or `|`, or the start of the line; an allow-list
//!    entry is such a whole name (case is ignored).
//!
//! 5. **Private ids** (plan DF, owner rulings; [`private_ids`]): the ids of the plans' private
//!    ledgers and reviews, which mean nothing to a reader of the public repository; public
//!    names of the same shape are kept by one named list ([`LOOK_ALIKES`]).
//!    - `--range` looks for them in the range's net diff (`git diff <base>...<head>`, from the
//!      merge base: the lines and the new file names the range adds as a whole, so an id a
//!      later commit of the range removed again is not one) and in every commit message of
//!      the range, `mergetag` headers included.
//!    - A push ([`scan_push`]) is judged commit by commit, since every pushed commit is
//!      published: each commit's own added lines (against its first parent, read as the other
//!      rules read them, UTF-16 and `-diff` files included), the names of the files it adds or
//!      renames, its message and `mergetag` headers, a pushed tag's message, and the pushed
//!      ref's name. Left out is every commit that a tip the remote has (for an existing branch
//!      too: another pushed branch merged in is public), or this clone's `origin/main`, reaches
//!      (main is public; a stale `origin/main` leaves out less, never more); the other rules
//!      still read all of `remote..local`. In a merge, a line another parent already holds at
//!      that path is the merged side's, not the merge's: only the merge's own lines (a conflict
//!      resolution) count. A push that rewrites the remote's history (its old tip is no
//!      ancestor of the new head: a reword, a rebase) doesn't count a line that the replaced
//!      commits already added at that path, which is public already; messages and names get no
//!      such pass. Lines are compared without a trailing carriage return, a whole blob's by its
//!      decoded lines. The pre-push hook is the only check that runs before a branch is public.
//!    - In a file line, an id in double quotes is a code value and kept; a message gets no
//!      such pass, and an id split at its hyphen across two message lines is found.
//!
//!    Nothing else looks for them. **New commits only, for now:** main still holds old ids
//!    from earlier plans; a later task (the first of the next plan after DF and 6c merge)
//!    cleans them and switches this check to the whole tree. A single revision (`--range
//!    <rev>`) gets no private-id check.
//!
//!    **Known limits.** These get through, by choice:
//!    - an id with no hyphen (a letter and one or two digits, `X7`), since that matches too
//!      much ordinary text and code; `Q` and a number is the exception, and is caught;
//!    - a label that starts with capitals, or a capital and a digit, instead of a task number
//!      (`ABC-some-word`, `X9-some-word`), and a finding id that starts with a review round's
//!      number (`R9-1`): both have the shape of ordinary text (`GPU-only`);
//!    - a label whose only part is one lowercase letter (`T<n>-x`), a capital word (`T<n>-FOO`)
//!      or digits (`T<n>-7`);
//!    - a plan 6c label after `/`, `.` or `-` (inside a path or a longer name);
//!    - in Markdown `_italics_`, any id but a probe row;
//!    - an id on the keep-list, which hides a probe row of that number (`R100`, `R128`);
//!    - a probe row with other letters, or inside quotes;
//!    - an id in a commit's author or committer name;
//!    - on a rewriting push, a second copy of an already public line at the same path.
//!
//!    These are refused though already public: a merge that brings in a file whose name holds
//!    an id (names get no merged-side pass), and a merge that puts already published lines
//!    under a path the branch renamed. A push from a clone that lacks the remote's old tip
//!    can't use the reword pass, so it refuses lines the replaced commits held. An id the check
//!    refuses is reworded or explained in plain words; one it lets through is the reviewer's to
//!    catch.
//!
//! Before paths and addresses are matched, `%5C`, `%2F`, `%40` and `%3A` are decoded, so a
//! percent-encoded path or address is still seen.
//!
//! **What is printed.** A finding names its place (`file:line`, a file name, a commit's or tag's
//! message line or identity, a pushed ref name) and what was found. A denylist finding names
//! only the entry's number, counted over the entries (blank and `#` lines don't count): never
//! the entry, the matched text or the line. A path finding shows the match masked (the first
//! character of the name, then `***`); an e-mail finding shows only the first character of the
//! local part, then `***@***`, never the domain. File and ref names are printed with every
//! finding in them replaced by `***`, so a name can't repeat what it leaks. A commit or tag
//! header is named by its key only when that is a standard key git writes (`gpgsig header`);
//! any other is `header #N`, by position, since a key can hold anything (R37). Nothing from a
//! binary file's bytes is ever printed.
//!
//! **Modes** ([`Mode`]): `--range` scans what a set of commits adds (every commit's lines,
//! paths, message and identities), `--tree` scans every tracked file at one commit, and
//! `--commits` checks identities only. Each blob is judged by its own bytes, never by
//! `.gitattributes`, and nothing is decided from a prefix (ruling R34): every blob is read as
//! (lossy) UTF-8 text, line by line; a blob with a NUL byte anywhere, or one that starts with a
//! UTF-16 byte-order mark, is also read as UTF-16LE and UTF-16BE from byte 0 and from byte 1,
//! and searched byte by byte for denylist entries (ASCII-case-folded, as UTF-8 and as UTF-16LE)
//! and profile paths (in its printable ASCII and UTF-16LE runs). In a blob with a NUL, every
//! reading reports only printable, delimited addresses of 8 characters or more (R35), since
//! random bytes look like short addresses surprisingly often; such an address may end at a
//! delimiter or at `.`, `!`, `?`, `/` or `-` (R37). Findings are deduplicated per line, kind and
//! raw match (a hash of the matched text, never the masked text, so two addresses that mask
//! alike stay two findings). `--tree` and `--range` pick whole-blob reading with the same test
//! (a NUL anywhere, or a byte-order mark); in `--range` other blobs are read by their added
//! lines. A deleted file adds nothing. Symlink targets are scanned as text; a submodule entry
//! has only its path (and `.gitmodules`, a normal file). Denylist entries shorter than 5
//! characters get a warning (by number).
//!
//! **Why every commit, not only the net diff.** History is public as well: a line added in one
//! commit and removed in the next is still published by the push. `--range` therefore reads each
//! commit's own patch against its first parent (`git log -p --diff-merges=first-parent`), which
//! covers every line the net `base...head` diff adds (merge resolutions included) and also the
//! lines that were added and then removed again. Revisions reach git on stdin, never as
//! arguments.
//!
//! **Commit and tag objects** are read raw (`git cat-file --batch`), so every header is seen,
//! and nothing is skipped except a well-formed object id or type (rulings R35 and R37):
//! `author`, `committer` and `tagger` get the identity rules on the e-mail (plus the path and
//! denylist rules, since a no-reply address can still hold a path) and the line rules on the
//! rest of the line (the name, anything after `>`, continuation lines); a `mergetag` header is
//! scanned as the tag it embeds; `gpgsig`, a malformed `tree`, `parent`, `object` or `type`,
//! `encoding` and unknown headers get the line rules on the whole header, key included; every
//! message line is read, signature blocks included. A message with a NUL (stored as UTF-16)
//! also gets the UTF-16 readings.
//!
//! **Pushes** ([`scan_push`]; in CI, `--ref-name`): the pushed ref's name (path, e-mail and
//! denylist rules), the
//! annotated tag it points at (following tags of tags), and its commits, private ids included
//! (item 5). For a ref new to the
//! remote, only what the push destination currently advertises (`git ls-remote <push URL>`, see
//! [`remote_tips`]) is excluded; stale remote-tracking refs are never trusted.
//!
//! **Fail closed.** Any git error, an unknown revision or unreadable output is an error (exit 2),
//! never a pass.

use super::guard::{escape_controls, normalize_path, resolve_commit, unquote_path};
use anyhow::{Context, Result, bail};
use lil_platform::names;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fmt;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The refusal when no denylist can be found.
pub const MISSING_DENYLIST: &str = "privacy denylist not found; see docs/dev/merge-guard.md";

/// The refusal when the denylist has no entries.
pub const EMPTY_DENYLIST: &str =
    "privacy denylist has no entries, so the scan can't be trusted; see docs/dev/merge-guard.md";

/// Placeholder profile names that may appear in a profile path (ruling R30), lowercase.
const PLACEHOLDERS: [&str; 7] = [
    "%userprofile%",
    "<user>",
    "<name>",
    "fake",
    "runneradmin",
    "public",
    "default",
];

// ---------------------------------------------------------------------------------------------
// The denylist.
// ---------------------------------------------------------------------------------------------

/// The private denylist: lowercase literal entries.
#[derive(Clone, PartialEq, Eq)]
pub struct Denylist {
    entries: Vec<String>,
}

/// Entries shorter than this many characters get a warning ([`Denylist::warnings`]).
pub const SHORT_ENTRY: usize = 5;

// Never print the entries, not even in a debug dump.
impl fmt::Debug for Denylist {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Denylist({} entries)", self.entries.len())
    }
}

/// Unicode format characters (general category Cf: zero-width spaces and joiners, bidi marks,
/// soft hyphens, tag characters, ...). They are invisible, so they are dropped before denylist
/// matching: `a<U+200B>b` must still match `ab`.
fn is_format_char(c: char) -> bool {
    matches!(
        c as u32,
        0x00AD
            | 0x0600..=0x0605
            | 0x061C
            | 0x06DD
            | 0x070F
            | 0x0890..=0x0891
            | 0x08E2
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0x110BD
            | 0x110CD
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0001
            | 0xE0020..=0xE007F
    )
}

/// Lowercases character by character, dropping format characters ([`is_format_char`]), so
/// offsets can be mapped back ([`lower_with_map`]).
fn lower(s: &str) -> String {
    s.chars()
        .filter(|c| !is_format_char(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// [`lower`], plus, for every byte of the result, the byte offset in `s` of the character it
/// came from (and one extra entry, `s.len()`).
fn lower_with_map(s: &str) -> (String, Vec<usize>) {
    let mut out = String::with_capacity(s.len());
    let mut map = Vec::with_capacity(s.len() + 1);
    for (i, c) in s.char_indices() {
        if is_format_char(c) {
            continue;
        }
        for l in c.to_lowercase() {
            let before = out.len();
            out.push(l);
            map.extend(std::iter::repeat_n(i, out.len() - before));
        }
    }
    map.push(s.len());
    (out, map)
}

impl Denylist {
    /// One entry per line; surrounding whitespace is trimmed; blank lines and lines starting
    /// with `#` are skipped. No entries is an error.
    pub fn parse(text: &str) -> Result<Denylist, String> {
        let entries: Vec<String> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(lower)
            .filter(|e| !e.is_empty())
            .collect();
        if entries.is_empty() {
            return Err(EMPTY_DENYLIST.to_string());
        }
        Ok(Denylist { entries })
    }

    /// One warning per entry shorter than [`SHORT_ENTRY`] characters. The entry itself is never
    /// shown; it still applies.
    pub fn warnings(&self) -> Vec<String> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.chars().count() < SHORT_ENTRY)
            .map(|(i, _)| {
                format!(
                    "privacy denylist entry {} is shorter than {SHORT_ENTRY} characters and may match random binary data or signature text",
                    i + 1
                )
            })
            .collect()
    }

    /// The 1-based numbers of the entries found in `text`.
    fn hits(&self, text: &str) -> Vec<usize> {
        let low = lower(text);
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| low.contains(e.as_str()))
            .map(|(i, _)| i + 1)
            .collect()
    }

    /// Entries as lowercase UTF-8 and UTF-16LE bytes, for searching binary blobs.
    fn byte_needles(&self) -> Vec<(usize, Vec<u8>, Vec<u8>)> {
        self.entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let utf16: Vec<u8> = e.encode_utf16().flat_map(u16::to_le_bytes).collect();
                (i + 1, e.as_bytes().to_vec(), utf16)
            })
            .collect()
    }

    /// Byte ranges of `text` that match any entry.
    fn ranges(&self, text: &str) -> Vec<(usize, usize)> {
        let (low, map) = lower_with_map(text);
        let mut out = Vec::new();
        for e in &self.entries {
            for (a, m) in low.match_indices(e.as_str()) {
                let last = map[a + m.len() - 1];
                let end = last + text[last..].chars().next().map_or(0, char::len_utf8);
                out.push((map[a], end));
            }
        }
        out
    }
}

/// Loads the denylist from the first of these that is there (ruling RN4): `env` (the
/// [`names::DENYLIST_ENV`] variable), else the first of `files` that exists. The variable is
/// there only when it is set and not blank after trimming; an unset or blank one is skipped. A
/// value that isn't UTF-8 is there, and an error. The source found first is the denylist even
/// when it has no entries (a variable with only comments, an empty or comment-only file), so
/// that is refused rather than skipped. Nothing found, or no entries, is an error.
pub fn load_denylist(env: Option<OsString>, files: &[&Path]) -> Result<Denylist, String> {
    if let Some(v) = env {
        let text = v
            .into_string()
            .map_err(|_| format!("{} isn't valid UTF-8", names::DENYLIST_ENV))?;
        if !text.trim().is_empty() {
            return Denylist::parse(&text);
        }
    }
    for file in files {
        match std::fs::read(file) {
            Ok(bytes) => {
                let text = String::from_utf8(bytes)
                    .map_err(|_| "the privacy denylist isn't valid UTF-8".to_string())?;
                return Denylist::parse(&text);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("couldn't read the privacy denylist: {}", e.kind())),
        }
    }
    Err(MISSING_DENYLIST.to_string())
}

/// The denylist file under `profile`: `<home>\privacy-denylist.txt`.
fn denylist_file_in(profile: &Path) -> PathBuf {
    profile.join(names::HOME_DIR).join("privacy-denylist.txt")
}

/// The real denylist: the environment variable, then the file under `%USERPROFILE%` when that
/// is set.
pub fn real_denylist() -> Result<Denylist, String> {
    let file = std::env::var_os("USERPROFILE")
        .filter(|p| !p.is_empty())
        .map(|p| denylist_file_in(Path::new(&p)));
    let files: Vec<&Path> = file.iter().map(PathBuf::as_path).collect();
    load_denylist(std::env::var_os(names::DENYLIST_ENV), &files)
}

// ---------------------------------------------------------------------------------------------
// Detection in one line of text.
// ---------------------------------------------------------------------------------------------

/// `line` with `%5C`, `%2F`, `%40` and `%3A` (any case) decoded, so an encoded path or address
/// is still seen. Nothing else is decoded.
fn percent_decoded(line: &str) -> std::borrow::Cow<'_, str> {
    if !line.contains('%') {
        return std::borrow::Cow::Borrowed(line);
    }
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let code = rest.get(i + 1..i + 3).map(str::to_ascii_uppercase);
        let decoded = match code.as_deref() {
            Some("5C") => Some('\\'),
            Some("2F") => Some('/'),
            Some("40") => Some('@'),
            Some("3A") => Some(':'),
            _ => None,
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &rest[i + 3..];
            }
            None => {
                out.push('%');
                rest = &rest[i + 1..];
            }
        }
    }
    out.push_str(rest);
    std::borrow::Cow::Owned(out)
}

/// Walks a line forward and keeps track of the token it is in (the text after the last
/// character matching `delim`) and of the first `://` in that token. The questions "which
/// token is this match in" and "does that token hold a URL scheme" then cost amortised O(1)
/// per match, never a rescan back to the start of the line, so a line with thousands of
/// matches stays linear (ruling R37, M5). Positions passed to [`TokenCursor::advance_to`] must
/// be character boundaries and must not decrease.
struct TokenCursor<'a> {
    line: &'a str,
    delim: fn(char) -> bool,
    /// Every byte before `pos` has been walked.
    pos: usize,
    /// The start of the current token (always a character boundary, however wide the
    /// delimiter before it is).
    start: usize,
    /// The first `://` in the current token, if one starts before `pos`, and whether the
    /// text from the token's start to it is a well-formed URL scheme.
    scheme: Option<(usize, bool)>,
    /// The first `/`, `@`, `?` or `#` at least 3 bytes after `scheme`, if one was walked.
    stop: Option<usize>,
}

impl<'a> TokenCursor<'a> {
    fn new(line: &'a str, delim: fn(char) -> bool) -> TokenCursor<'a> {
        TokenCursor {
            line,
            delim,
            pos: 0,
            start: 0,
            scheme: None,
            stop: None,
        }
    }

    fn advance_to(&mut self, to: usize) {
        while self.pos < to {
            let Some(c) = self.line[self.pos..].chars().next() else {
                return;
            };
            let i = self.pos;
            self.pos += c.len_utf8();
            if (self.delim)(c) {
                self.start = self.pos;
                self.scheme = None;
                self.stop = None;
                continue;
            }
            match self.scheme {
                None if self.line[i..].starts_with("://") => {
                    let scheme = &self.line[self.start..i];
                    let ok = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                        && scheme
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
                    self.scheme = Some((i, ok));
                }
                Some((s, _))
                    if self.stop.is_none() && i >= s + 3 && matches!(c, '/' | '@' | '?' | '#') =>
                {
                    self.stop = Some(i);
                }
                _ => {}
            }
        }
    }

    /// The first `://` wholly inside the current token before `end` (the position walked to).
    fn scheme_before(&self, end: usize) -> Option<(usize, bool)> {
        self.scheme.filter(|(s, _)| s + 3 <= end)
    }
}

fn is_sep(c: char) -> bool {
    c == '\\' || c == '/'
}

/// Characters that end a profile-name segment (control characters and U+FFFD too, so a NUL or
/// an undecodable byte in a binary ends a name).
fn ends_segment(c: char) -> bool {
    is_sep(c) || c.is_whitespace() || c.is_control() || matches!(c, '"' | '\'' | '`' | '\u{FFFD}')
}

/// A profile path in a line: `start..seg_start` is the drive, `Users` and separators, and
/// `seg_start..seg_end` the name segment.
#[derive(Debug, Clone, Copy)]
struct PathHit {
    start: usize,
    seg_start: usize,
    seg_end: usize,
}

fn is_placeholder(seg: &str) -> bool {
    let trimmed = seg.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}']);
    if !trimmed.chars().any(char::is_alphanumeric) {
        return true;
    }
    let low = lower(trimmed);
    PLACEHOLDERS.contains(&low.as_str())
}

/// What ends a token when deciding whether a `/x/` form sits inside a web URL.
fn ends_path_token(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '(' | '<')
}

/// The start of the drive (`X:` or `/x`) that `Users` at byte `users_at` belongs to, or `None`.
/// `tokens` walks `line` with [`ends_path_token`].
fn drive_before(line: &str, users_at: usize, tokens: &mut TokenCursor<'_>) -> Option<usize> {
    let b = line.as_bytes();
    // At least one separator between the drive and `Users`.
    let mut k = users_at;
    while k > 0 && (b[k - 1] == b'\\' || b[k - 1] == b'/') {
        k -= 1;
    }
    if k == users_at || k == 0 {
        return None;
    }
    // `X:` with nothing alphanumeric right before the letter.
    if b[k - 1] == b':' && k >= 2 && b[k - 2].is_ascii_alphabetic() {
        let letter = k - 2;
        if letter == 0 || !b[letter - 1].is_ascii_alphanumeric() {
            return Some(letter);
        }
        return None;
    }
    // The UNC admin share `\\host\x$\Users`.
    if b[k - 1] == b'$'
        && k >= 3
        && b[k - 2].is_ascii_alphabetic()
        && (b[k - 3] == b'\\' || b[k - 3] == b'/')
    {
        return Some(k - 3);
    }
    // `/x/Users`: a single letter between two slashes, not inside a web URL (`file://` URLs
    // are paths, so they count).
    if b[k - 1].is_ascii_alphabetic() && k >= 2 && b[k - 2] == b'/' && b[k] == b'/' {
        let slash = k - 2;
        tokens.advance_to(slash);
        if let Some((pos, _)) = tokens.scheme_before(slash) {
            let is_file = pos >= tokens.start + 4 && b[pos - 4..pos].eq_ignore_ascii_case(b"file");
            if !is_file {
                return None;
            }
        }
        return Some(slash);
    }
    None
}

fn profile_paths(line: &str) -> Vec<PathHit> {
    let b = line.as_bytes();
    let mut out = Vec::new();
    let mut tokens = TokenCursor::new(line, ends_path_token);
    let mut i = 0;
    while i + 5 <= b.len() {
        if !b[i..i + 5].eq_ignore_ascii_case(b"users") {
            i += 1;
            continue;
        }
        let users_at = i;
        i += 5;
        let Some(start) = drive_before(line, users_at, &mut tokens) else {
            continue;
        };
        // One or more separators after `Users`, then the segment.
        let mut j = users_at + 5;
        while j < b.len() && (b[j] == b'\\' || b[j] == b'/') {
            j += 1;
        }
        if j == users_at + 5 {
            continue;
        }
        let seg_end = line[j..].find(ends_segment).map_or(line.len(), |n| j + n);
        if seg_end == j || is_placeholder(&line[j..seg_end]) {
            continue;
        }
        out.push(PathHit {
            start,
            seg_start: j,
            seg_end,
        });
        i = seg_end;
    }
    out
}

/// An e-mail address in a line: `local_start..at` is the local part, `at + 1..end` the domain.
#[derive(Debug, Clone, Copy)]
struct MailHit {
    local_start: usize,
    at: usize,
    end: usize,
}

/// Bytes of a local part: ASCII letters, digits, `._%+-`, and any non-ASCII character (every
/// byte of a multi-byte UTF-8 character is 0x80 or above, so whole characters are taken).
fn is_local_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'%' | b'+' | b'-') || c >= 0x80
}

/// `2x`, `3x`, ...: the scale suffix of a high-DPI asset name (`icon@2x.png`).
fn is_scale_suffix(label: &str) -> bool {
    label.len() >= 2
        && label[..label.len() - 1].bytes().all(|b| b.is_ascii_digit())
        && label.ends_with(['x', 'X'])
}

/// Every syntactically plausible `<local>@<domain>.<tld>` in `line`, allowed or not.
fn all_emails(line: &str) -> Vec<MailHit> {
    let b = line.as_bytes();
    let mut out = Vec::new();
    for (at, _) in line.match_indices('@') {
        // Local parts are at most 64 characters (RFC 5321); the cap keeps a long run of
        // undecodable bytes from making this quadratic.
        let mut s = at;
        while s > 0 && at - s < 256 && is_local_char(b[s - 1]) {
            s -= 1;
        }
        while !line.is_char_boundary(s) {
            s += 1;
        }
        while s < at && b[s] == b'.' {
            s += 1;
        }
        if s == at {
            continue;
        }
        let mut e = at + 1;
        while e < b.len()
            && e - at <= 255
            && (b[e].is_ascii_alphanumeric() || b[e] == b'.' || b[e] == b'-')
        {
            e += 1;
        }
        while e > at + 1 && (b[e - 1] == b'.' || b[e - 1] == b'-') {
            e -= 1;
        }
        // A hyphen glued to the end (`<local>@<domain>.com-x`): the address ends at the hyphen
        // when the letters before it make a top-level domain (ruling R37, M2).
        if let Some(d) = line[at + 1..e].rfind('.').map(|d| at + 1 + d)
            && let Some(h) = line[d + 1..e].find('-')
            && line[d + 1..d + 1 + h]
                .bytes()
                .all(|c| c.is_ascii_alphabetic())
        {
            e = d + 1 + h;
        }
        let domain = &line[at + 1..e];
        let labels: Vec<&str> = domain.split('.').collect();
        let tld = labels.last().copied().unwrap_or("");
        if labels.len() < 2
            || labels.iter().any(|l| l.is_empty())
            || tld.len() < 2
            || !tld.chars().all(|c| c.is_ascii_alphabetic())
            || (labels.len() == 2 && is_scale_suffix(labels[0]))
        {
            continue;
        }
        out.push(MailHit {
            local_start: s,
            at,
            end: e,
        });
    }
    out
}

fn is_test_domain(domain: &str) -> bool {
    let reserved_tld = ["invalid", "example", "test"]
        .iter()
        .any(|t| domain == *t || domain.ends_with(&format!(".{t}")));
    let reserved = ["example.com", "example.org", "example.net"]
        .iter()
        .any(|d| domain == *d || domain.ends_with(&format!(".{d}")));
    reserved_tld || reserved
}

/// `true` when the address is one of the GitHub no-reply forms commits may carry.
fn is_github_no_reply(addr: &str) -> bool {
    let a = addr.to_ascii_lowercase();
    a == "noreply@github.com"
        || a.strip_suffix("@users.noreply.github.com")
            .is_some_and(|l| !l.is_empty() && !l.contains('@'))
}

/// What ends a token when deciding whether an address is URL userinfo.
fn ends_mail_token(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '(' | '<' | '[')
}

/// `true` when `local@domain` in its line may stay in the repository. `tokens` walks `line`
/// with [`ends_mail_token`]; addresses must be asked about in order.
fn email_allowed(line: &str, m: MailHit, tokens: &mut TokenCursor<'_>) -> bool {
    // `scheme://<user>@<domain>@host`: the real userinfo hides an address; never allowed.
    if line.as_bytes().get(m.end) == Some(&b'@') {
        return false;
    }
    let local = line[m.local_start..m.at].to_ascii_lowercase();
    let domain = line[m.at + 1..m.end].to_ascii_lowercase();
    if domain == "users.noreply.github.com"
        || is_test_domain(&domain)
        || matches!(
            (local.as_str(), domain.as_str()),
            ("noreply", "github.com") | ("noreply", "anthropic.com") | ("git", "github.com")
        )
    {
        return true;
    }
    // URL userinfo: `scheme://user[:password]@host`. The token before the local part must hold
    // a `://` with a well-formed scheme before it and no `/`, `@`, `?` or `#` after it.
    tokens.advance_to(m.local_start);
    if let Some((_, scheme_ok)) = tokens.scheme_before(m.local_start)
        && scheme_ok
        && tokens.stop.is_none()
    {
        return true;
    }
    // The scp-style remote `user@github.com:owner/repo` (and `user@github.com/...`).
    domain == "github.com" && matches!(line.as_bytes().get(m.end), Some(b':' | b'/'))
}

fn emails(line: &str) -> Vec<MailHit> {
    let mut tokens = TokenCursor::new(line, ends_mail_token);
    all_emails(line)
        .into_iter()
        .filter(|m| !email_allowed(line, *m, &mut tokens))
        .collect()
}

/// The first character of `s` (escaped), then `***`.
fn first_then_stars(s: &str) -> String {
    let first: String = s.chars().take(1).collect();
    format!("{}***", escape_controls(&first))
}

fn mask_path(line: &str, h: PathHit) -> String {
    let more = if h.seg_end < line.len() { "\\…" } else { "" };
    format!(
        "{}{}{more}",
        escape_controls(&line[h.start..h.seg_start]),
        first_then_stars(&line[h.seg_start..h.seg_end])
    )
}

/// The local part's first character, then `***@***`: the domain is never shown.
fn mask_address(addr: &str) -> String {
    match addr.rsplit_once('@') {
        Some((local, _)) => format!("{}@***", first_then_stars(local)),
        None => first_then_stars(addr),
    }
}

fn mask_email(line: &str, m: MailHit) -> String {
    mask_address(&line[m.local_start..m.end])
}

/// What a finding is. The strings are already masked.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum What {
    /// A user-profile path (masked).
    ProfilePath(String),
    /// An e-mail address (masked).
    Email(String),
    /// A denylist entry, by its 1-based number.
    Denylist(usize),
    /// A commit author e-mail that isn't a GitHub no-reply address (masked).
    AuthorEmail(String),
    /// A commit committer e-mail that isn't a GitHub no-reply address (masked).
    CommitterEmail(String),
    /// A `Co-Authored-By:` or `Signed-off-by:` e-mail that isn't allowed (masked).
    TrailerEmail(String),
    /// An annotated tag's tagger e-mail that isn't a GitHub no-reply address (masked).
    TaggerEmail(String),
    /// A user-profile path inside a binary file (never shown).
    BinaryProfilePath,
    /// A model, LoRA or custom-node name in a recorded fixture that isn't on the fixtures'
    /// allow-list (masked).
    FixtureName(String),
    /// An id from a plan's private ledger or review ([`private_ids`]), as written.
    PrivateId(String),
}

impl fmt::Display for What {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            What::ProfilePath(m) => write!(f, "a user-profile path ({m}); write %USERPROFILE%"),
            What::Email(m) => write!(f, "an e-mail address ({m})"),
            What::Denylist(n) => write!(f, "matches private denylist entry {n}"),
            What::AuthorEmail(m) => write!(
                f,
                "author e-mail {m} isn't a GitHub no-reply address (set user.email to your <id>+<login>@users.noreply.github.com address)"
            ),
            What::CommitterEmail(m) => write!(
                f,
                "committer e-mail {m} isn't a GitHub no-reply address (set user.email to your <id>+<login>@users.noreply.github.com address)"
            ),
            What::TrailerEmail(m) => write!(
                f,
                "trailer e-mail {m} isn't noreply@anthropic.com or a GitHub no-reply address"
            ),
            What::TaggerEmail(m) => write!(
                f,
                "tagger e-mail {m} isn't a GitHub no-reply address (set user.email to your <id>+<login>@users.noreply.github.com address)"
            ),
            What::BinaryProfilePath => write!(
                f,
                "a user-profile path in binary content (not shown); write %USERPROFILE%"
            ),
            What::FixtureName(m) => write!(
                f,
                "a model, LoRA or custom-node name ({m}) that isn't on the fixtures' allow-list \
                 ({FIXTURE_ALLOW_LIST}); scrub it or list it there"
            ),
            What::PrivateId(id) => write!(
                f,
                "a private ledger or review id ({id}); say what it means in plain words (public \
                 ids such as QA-086 or PDF-R2 stay)"
            ),
        }
    }
}

/// One finding: where, and what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// Already escaped and redacted.
    pub place: String,
    pub what: What,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.place, self.what)
    }
}

/// Profile paths, e-mail addresses and denylist entries in one line (ordered by kind).
pub fn scan_line(line: &str, deny: &Denylist) -> Vec<What> {
    scan_line_with(line, deny, true)
}

fn scan_line_with(line: &str, deny: &Denylist, with_emails: bool) -> Vec<What> {
    let rule = if with_emails {
        EmailRule::Normal
    } else {
        EmailRule::Off
    };
    scan_line_rule(line, deny, rule)
}

/// Which addresses a line reading reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EmailRule {
    /// None (a trailer line, judged by the trailer rule instead).
    Off,
    /// Every address that isn't allowed.
    Normal,
    /// Only addresses whose local part is printable (no control character, no U+FFFD, no
    /// non-ASCII whitespace; ruling R35), that are at least [`MIN_BINARY_ADDRESS`] characters
    /// long, that start at a delimiter ([`delimits`]) or the line's start, and that end at one
    /// ([`ends_address`], which also takes `.`, `!`, `?`, `/` and `-`) or the line's end. For
    /// readings of a blob with a NUL, where random bytes would otherwise look like addresses.
    Printable,
}

/// The shortest address reported from a blob with a NUL. Shorter printable matches turn up in
/// random bytes (see the fix-round-3 report).
const MIN_BINARY_ADDRESS: usize = 8;

/// A character that can stand right before or after an address embedded in binary data: a
/// control character (a NUL terminator, a length byte), whitespace, or punctuation that
/// brackets or separates text.
fn delimits(c: char) -> bool {
    c.is_control() || c.is_whitespace() || "<>()[]{}\"'`,;:=|".contains(c)
}

/// A character that can stand right after an address embedded in binary data: anything that
/// [`delimits`], or sentence and path punctuation (`.`, `!`, `?`, `/`, `-`; ruling R37, M2).
/// The domain never ends in `.` or `-` (they are trimmed), so these always follow it.
fn ends_address(c: char) -> bool {
    delimits(c) || matches!(c, '.' | '!' | '?' | '/' | '-')
}

/// A character a real address's local part can hold, seen in binary data.
fn printable_local_char(c: char) -> bool {
    c.is_ascii_graphic()
        || (!c.is_ascii() && !c.is_control() && !c.is_whitespace() && c != '\u{FFFD}')
}

fn scan_line_rule(line: &str, deny: &Denylist, rule: EmailRule) -> Vec<What> {
    scan_line_hits(line, deny, rule)
        .into_iter()
        .map(|h| h.what)
        .collect()
}

/// A hash of the raw text a finding matched. Findings are deduplicated by it (with the line and
/// kind), never by the masked text, so two different addresses that mask alike stay two
/// findings (ruling R37, M3). The raw text itself is never kept or printed.
fn raw_key(kind: u8, raw: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    kind.hash(&mut h);
    raw.hash(&mut h);
    h.finish()
}

/// One match in a line: what it is (masked) and [`raw_key`] of what it matched.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct LineHit {
    what: What,
    raw: u64,
}

/// [`scan_line_rule`], with the raw identity of every match.
fn scan_line_hits(line: &str, deny: &Denylist, rule: EmailRule) -> Vec<LineHit> {
    let decoded = percent_decoded(line);
    let line = decoded.as_ref();
    let mut out: Vec<LineHit> = profile_paths(line)
        .into_iter()
        .map(|h| LineHit {
            what: What::ProfilePath(mask_path(line, h)),
            raw: raw_key(0, &line[h.start..h.seg_end]),
        })
        .collect();
    if rule != EmailRule::Off {
        out.extend(
            emails(line)
                .into_iter()
                .filter(|m| {
                    rule == EmailRule::Normal
                        || (line[m.local_start..m.at].chars().all(printable_local_char)
                            && line[m.local_start..m.end].chars().count() >= MIN_BINARY_ADDRESS
                            && line[..m.local_start]
                                .chars()
                                .next_back()
                                .is_none_or(delimits)
                            && line[m.end..].chars().next().is_none_or(ends_address))
                })
                .map(|m| LineHit {
                    what: What::Email(mask_email(line, m)),
                    raw: raw_key(1, &line[m.local_start..m.end]),
                }),
        );
    }
    out.extend(deny.hits(line).into_iter().map(|n| LineHit {
        what: What::Denylist(n),
        raw: raw_key(2, &n.to_string()),
    }));
    out
}

/// `text` (a path) escaped for printing, with every finding in it replaced by `***`.
fn redact(text: &str, deny: &Denylist) -> String {
    let decoded = percent_decoded(text);
    let text = decoded.as_ref();
    let mut hidden = vec![false; text.len()];
    let mut hide = |a: usize, b: usize| hidden[a..b].iter_mut().for_each(|h| *h = true);
    for (a, b) in deny.ranges(text) {
        hide(a, b);
    }
    for h in profile_paths(text) {
        hide(h.seg_start, h.seg_end);
    }
    for m in emails(text) {
        hide(m.local_start, m.end);
    }
    let mut out = String::new();
    let mut in_hidden = false;
    for (i, c) in text.char_indices() {
        if hidden[i] {
            if !in_hidden {
                out.push_str("***");
            }
            in_hidden = true;
        } else {
            in_hidden = false;
            out.push_str(&escape_controls(&c.to_string()));
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Git.
// ---------------------------------------------------------------------------------------------

/// Every git the scan runs: replacement refs (`git replace`) are never followed, so a commit
/// can't be shown to the scan as another one.
fn scanner_git() -> Command {
    let mut cmd = super::root::git_command();
    cmd.env("GIT_NO_REPLACE_OBJECTS", "1");
    cmd
}

fn git_command(repo: &Path, args: &[&str]) -> Command {
    let mut cmd = scanner_git();
    cmd.arg("-C")
        .arg(repo)
        .args(["-c", "core.quotepath=off"])
        .args(args);
    cmd
}

fn git(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = git_command(repo, args)
        .output()
        .context("could not run git")?;
    if !out.status.success() {
        bail!(
            "git {} failed: {}",
            args.first().copied().unwrap_or(""),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out.stdout)
}

/// [`git`], with `input` written to git's stdin (from a thread, so a large output can't
/// deadlock against it).
fn git_stdin(repo: &Path, args: &[&str], input: String) -> Result<Vec<u8>> {
    let mut child = git_command(repo, args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("could not run git")?;
    let mut stdin = child.stdin.take().context("git: no stdin")?;
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let out = child.wait_with_output().context("could not run git")?;
    let _ = writer.join();
    if !out.status.success() {
        bail!(
            "git {} failed: {}",
            args.first().copied().unwrap_or(""),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out.stdout)
}

/// `true` when `sha` names a commit (or a tag that peels to one) in `repo`.
pub fn has_commit(repo: &Path, sha: &str) -> bool {
    !sha.starts_with('-')
        && scanner_git()
            .arg("-C")
            .arg(repo)
            .args(["cat-file", "-e", &format!("{sha}^{{commit}}")])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
}

/// Which of `shas` [`has_commit`] would say this repository holds, with one `git cat-file
/// --batch-check` for all of them (`<id>^{commit}`, so a tag that peels to a commit counts and
/// anything else doesn't). An id that isn't one, or an answer that can't be read, counts as
/// not held; so does every id when git can't run, which means scanning more, never less.
pub fn held_commits(repo: &Path, shas: &[String]) -> HashSet<String> {
    let asked: Vec<&String> = shas.iter().filter(|s| is_sha(s)).collect();
    if asked.is_empty() {
        return HashSet::new();
    }
    let input: String = asked.iter().map(|s| format!("{s}^{{commit}}\n")).collect();
    let Ok(out) = git_stdin(repo, &["cat-file", "--batch-check"], input) else {
        return HashSet::new();
    };
    let text = String::from_utf8_lossy(&out);
    let answers: Vec<&str> = text.lines().collect();
    if answers.len() != asked.len() {
        return HashSet::new();
    }
    asked
        .into_iter()
        .zip(answers)
        .filter(|(_, answer)| answer.split_whitespace().nth(1) == Some("commit"))
        .map(|(sha, _)| sha.clone())
        .collect()
}

/// Every object id the remote currently advertises (`git ls-remote <remote>`), tags and their
/// peeled commits included. `remote` should be the push URL git passed to the hook, so that a
/// `pushurl` or `pushInsteadOf` is honoured. A failure is an error: the caller refuses rather
/// than guess. Names or URLs starting with `-`, and the `ext::` transport (which runs a
/// command), are refused.
pub fn remote_tips(repo: &Path, remote: &str) -> Result<Vec<String>> {
    if remote.is_empty() || remote.starts_with('-') {
        bail!("no usable remote name or URL to ask what the remote has");
    }
    if remote.to_ascii_lowercase().starts_with("ext::") {
        bail!("the ext:: transport runs a command, so it isn't asked");
    }
    let out = git(repo, &["ls-remote", remote])?;
    let mut shas: Vec<String> = String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|s| is_sha(s))
        .map(str::to_string)
        .collect();
    shas.sort();
    shas.dedup();
    Ok(shas)
}

/// Decodes `bytes` as UTF-16 (lossily; a byte-order mark becomes a format character, which the
/// denylist ignores).
fn decode_utf16(bytes: &[u8], little_endian: bool) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| {
            if little_endian {
                u16::from_le_bytes(*p)
            } else {
                u16::from_be_bytes(*p)
            }
        })
        .collect();
    String::from_utf16_lossy(&units)
}

fn contains_bytes(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

/// The printable runs of a blob, read both as ASCII and as UTF-16LE in both alignments (at
/// least 4 characters each).
fn printable_runs(bytes: &[u8]) -> Vec<String> {
    let printable = |b: u8| (0x20..0x7F).contains(&b);
    let mut out = Vec::new();
    let flush = |cur: &mut String, out: &mut Vec<String>| {
        if cur.len() >= 4 {
            out.push(std::mem::take(cur));
        }
        cur.clear();
    };
    let mut cur = String::new();
    for &b in bytes {
        if printable(b) {
            cur.push(b as char);
        } else {
            flush(&mut cur, &mut out);
        }
    }
    flush(&mut cur, &mut out);
    for start in [0, 1] {
        for pair in bytes[start.min(bytes.len())..].as_chunks::<2>().0 {
            if printable(pair[0]) && pair[1] == 0 {
                cur.push(pair[0] as char);
            } else {
                flush(&mut cur, &mut out);
            }
        }
        flush(&mut cur, &mut out);
    }
    out
}

/// The byte search of a blob with a NUL, without any of its bytes in the result: the denylist
/// entries (ASCII-folded blob against each entry's UTF-8 and UTF-16LE bytes) and user-profile
/// paths (in the blob's printable ASCII and UTF-16LE runs, with the usual placeholder rules).
fn binary_findings(bytes: &[u8], deny: &Denylist) -> Vec<What> {
    let folded = bytes.to_ascii_lowercase();
    let mut out = Vec::new();
    if printable_runs(bytes)
        .iter()
        .any(|run| !profile_paths(&percent_decoded(run)).is_empty())
    {
        out.push(What::BinaryProfilePath);
    }
    for (n, utf8, utf16) in deny.byte_needles() {
        if contains_bytes(&folded, &utf8) || contains_bytes(&folded, &utf16) {
            out.push(What::Denylist(n));
        }
    }
    out
}

/// One finding in a whole blob: the line (in the reading named by `reading`), or none for the
/// byte search.
#[derive(Debug, Clone, PartialEq, Eq)]
struct BlobHit {
    line: Option<usize>,
    reading: Option<&'static str>,
    what: What,
}

impl BlobHit {
    /// `path:3`, `path:3 (UTF-16LE, commit abc)`, `path (binary, commit abc)`. `suffix` starts
    /// with `, ` or is empty.
    fn place(&self, shown_path: &str, suffix: &str) -> String {
        match (self.line, self.reading) {
            (Some(n), None) if suffix.is_empty() => format!("{shown_path}:{n}"),
            (Some(n), None) => format!("{shown_path}:{n} ({})", &suffix[2..]),
            (Some(n), Some(r)) => format!("{shown_path}:{n} ({r}{suffix})"),
            (None, _) => format!("{shown_path} (binary{suffix})"),
        }
    }
}

/// The UTF-16 readings of bytes that may be UTF-16: little- and big-endian, each from byte 0
/// and from byte 1.
const UTF16_READINGS: [(&str, bool, usize); 4] = [
    ("UTF-16LE", true, 0),
    ("UTF-16LE", true, 1),
    ("UTF-16BE", false, 0),
    ("UTF-16BE", false, 1),
];

/// `true` for a blob that is read whole, in every reading ([`blob_findings`]): one with a NUL
/// byte anywhere, or one that starts with a UTF-16 byte-order mark (`FF FE` or `FE FF`; UTF-16
/// text of CJK or Cyrillic characters has no NUL). `--tree` and `--range` both decide with this
/// one test (ruling R37, I2), so a BOM file is decoded in range mode as well.
fn read_whole(bytes: &[u8]) -> bool {
    bytes.contains(&0) || bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF])
}

/// Every finding in a whole blob (rulings R34, R35 and R37; nothing is decided from a prefix):
///
/// - every blob is read as (lossy) UTF-8 text, line by line;
/// - a blob that [`read_whole`] picks (a NUL byte anywhere, or a UTF-16 byte-order mark) is also
///   read as UTF-16LE and UTF-16BE, each from byte 0 and from byte 1, line by line, and gets
///   the binary byte search ([`binary_findings`]);
/// - in a blob with a NUL, every reading reports only printable addresses
///   ([`EmailRule::Printable`]): random bytes look like addresses surprisingly often.
///
/// Findings are deduplicated by what they matched ([`raw_key`]), never by the masked text: one
/// per line, kind and raw match in the UTF-8 reading; one per kind and raw match across the four
/// UTF-16 readings (they overlap, and the first, with its line, is kept); and the byte search
/// only adds what neither reading found.
fn blob_findings(bytes: &[u8], deny: &Denylist) -> Vec<BlobHit> {
    let rule = if bytes.contains(&0) {
        EmailRule::Printable
    } else {
        EmailRule::Normal
    };
    let mut out: Vec<BlobHit> = Vec::new();
    let mut seen: HashSet<(usize, LineHit)> = HashSet::new();
    let text = String::from_utf8_lossy(bytes);
    for (n, line) in text.split('\n').enumerate() {
        for hit in scan_line_hits(line, deny, rule) {
            let what = hit.what.clone();
            if seen.insert((n + 1, hit)) {
                out.push(BlobHit {
                    line: Some(n + 1),
                    reading: None,
                    what,
                });
            }
        }
    }
    if !read_whole(bytes) {
        return out;
    }
    let mut wide_seen: HashSet<LineHit> = HashSet::new();
    for (reading, le, start) in UTF16_READINGS {
        let decoded = decode_utf16(&bytes[start.min(bytes.len())..], le);
        for (n, line) in decoded.split('\n').enumerate() {
            for hit in scan_line_hits(line, deny, rule) {
                let what = hit.what.clone();
                if wide_seen.insert(hit) {
                    out.push(BlobHit {
                        line: Some(n + 1),
                        reading: Some(reading),
                        what,
                    });
                }
            }
        }
    }
    let found: HashSet<What> = out.iter().map(|h| h.what.clone()).collect();
    let any_path = found.iter().any(|w| matches!(w, What::ProfilePath(_)));
    for what in binary_findings(bytes, deny) {
        let already = match &what {
            What::BinaryProfilePath => any_path,
            w => found.contains(w),
        };
        if !already {
            out.push(BlobHit {
                line: None,
                reading: None,
                what,
            });
        }
    }
    out
}

/// Reads every object in `shas` through one `git cat-file --batch` and hands each to `each`.
fn each_object(repo: &Path, shas: &[String], mut each: impl FnMut(&str, &[u8])) -> Result<()> {
    if shas.is_empty() {
        return Ok(());
    }
    let mut child = scanner_git()
        .arg("-C")
        .arg(repo)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("could not run git cat-file")?;
    let mut stdin = child.stdin.take().context("git cat-file: no stdin")?;
    let request: String = shas.iter().map(|s| format!("{s}\n")).collect();
    let writer = std::thread::spawn(move || stdin.write_all(request.as_bytes()));
    let mut reader = BufReader::new(child.stdout.take().context("git cat-file: no stdout")?);
    let mut result = Ok(());
    for sha in shas {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 {
            result = Err(anyhow::anyhow!("git cat-file stopped before {sha}"));
            break;
        }
        let fields: Vec<&str> = header.split_whitespace().collect();
        let [got, _kind, size] = fields[..] else {
            result = Err(anyhow::anyhow!(
                "git cat-file: object {sha} can't be read ({})",
                header.trim()
            ));
            break;
        };
        if got != sha {
            result = Err(anyhow::anyhow!("git cat-file answered {got} for {sha}"));
            break;
        }
        let size: usize = size.parse().context("git cat-file: bad size")?;
        let mut buf = vec![0; size + 1];
        reader.read_exact(&mut buf)?;
        buf.pop();
        each(sha, &buf);
    }
    drop(reader);
    let _ = writer.join();
    let status = child.wait()?;
    result?;
    if !status.success() {
        bail!("git cat-file --batch failed");
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Recorded fixtures (QA-067).
// ---------------------------------------------------------------------------------------------

/// The folder of the recorded fixtures (`lil test --real --record`), as a tree path prefix.
pub const RECORDED_FIXTURES: &str = "crates/lil-testkit/fixtures/";

/// The fixtures' allow-list: one model, LoRA or custom-node name per line; blank lines and `#`
/// lines are ignored.
pub const FIXTURE_ALLOW_LIST: &str = "crates/lil-testkit/fixtures/allow-list.txt";

/// The file name endings of model and LoRA files, lowercase.
pub const MODEL_EXTENSIONS: [&str; 8] = [
    ".safetensors",
    ".ckpt",
    ".pt",
    ".pth",
    ".bin",
    ".gguf",
    ".sft",
    ".onnx",
];

/// The fixtures' allow-list: names, ASCII-lowercased.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AllowList {
    names: Vec<String>,
}

impl AllowList {
    pub fn parse(text: &str) -> AllowList {
        AllowList {
            names: text
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(str::to_ascii_lowercase)
                .collect(),
        }
    }

    /// Whether the name that ends at byte `end` of `lower` (an ASCII-lowercased line) is listed: an
    /// entry is the text just before `end`, and starts at the line's start or after a
    /// [`ends_fixture_name`] character.
    fn allows(&self, lower: &str, end: usize) -> bool {
        let before = &lower[..end];
        self.names.iter().any(|name| {
            before
                .strip_suffix(name.as_str())
                .is_some_and(|rest| rest.chars().next_back().is_none_or(ends_fixture_name))
        })
    }
}

/// `true` for a character that ends a name in a fixture line (looking back from it):
/// whitespace among them, so `ckpt_name: name.safetensors` is read as the name alone.
fn ends_fixture_name(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\'' | '`' | '/' | '\\' | ':' | '=' | ',' | ';' | '<' | '>' | '|'
        )
}

/// `true` for a file under [`RECORDED_FIXTURES`] other than the allow-list itself.
pub fn is_recorded_fixture(path: &str) -> bool {
    path.starts_with(RECORDED_FIXTURES) && path != FIXTURE_ALLOW_LIST
}

/// The unlisted model, LoRA and custom-node names in one fixture line, masked.
pub fn fixture_names(line: &str, allow: &AllowList) -> Vec<What> {
    // ASCII case only, so byte offsets stay those of `line`.
    let lower = &line.to_ascii_lowercase();
    let name_start = |end: usize| {
        lower[..end]
            .char_indices()
            .rev()
            .find(|&(_, c)| ends_fixture_name(c))
            .map_or(0, |(i, c)| i + c.len_utf8())
    };
    let mut out = Vec::new();
    for ext in MODEL_EXTENSIONS {
        for (at, _) in lower.match_indices(ext) {
            let end = at + ext.len();
            let next = lower[end..].chars().next();
            if next.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-') {
                continue;
            }
            let start = name_start(at);
            if start == at || allow.allows(lower, end) {
                continue;
            }
            out.push(What::FixtureName(format!(
                "{}{ext}",
                first_then_stars(&lower[start..at])
            )));
        }
    }
    const NODES: &str = "custom_nodes";
    for (at, _) in lower.match_indices(NODES) {
        let rest = &lower[at + NODES.len()..];
        let Some(sep) = rest
            .chars()
            .next()
            .filter(|c| matches!(c, '/' | '\\' | '.'))
        else {
            continue;
        };
        let skipped = rest.len() - rest.trim_start_matches(sep).len();
        let start = at + NODES.len() + skipped;
        let end = lower[start..]
            .char_indices()
            .find(|&(_, c)| ends_fixture_name(c) || (sep == '.' && c == '.'))
            .map_or(lower.len(), |(i, _)| start + i);
        if start == end || allow.names.iter().any(|n| *n == lower[start..end]) {
            continue;
        }
        out.push(What::FixtureName(format!(
            "{NODES}{sep}{}",
            first_then_stars(&lower[start..end])
        )));
    }
    out
}

/// The fixtures' allow-list at `commit` (already a SHA): empty when there is none.
fn fixture_allow_list(repo: &Path, commit: &str) -> Result<AllowList> {
    let listing = git(repo, &["ls-tree", "-z", commit, "--", FIXTURE_ALLOW_LIST])?;
    let listing = String::from_utf8_lossy(&listing);
    let Some(entry) = listing.split('\0').find(|e| !e.is_empty()) else {
        return Ok(AllowList::default());
    };
    let sha = entry
        .split_once('\t')
        .and_then(|(meta, _)| meta.split_whitespace().nth(2))
        .with_context(|| format!("git ls-tree: unexpected entry `{}`", escape_controls(entry)))?
        .to_string();
    let mut text = String::new();
    each_object(repo, std::slice::from_ref(&sha), |_, bytes| {
        text = String::from_utf8_lossy(bytes).into_owned();
    })?;
    Ok(AllowList::parse(&text))
}

/// The unlisted names in a recorded fixture's bytes, by 1-based line, read as (lossy) UTF-8.
fn fixture_findings(bytes: &[u8], allow: &AllowList) -> Vec<(usize, What)> {
    String::from_utf8_lossy(bytes)
        .lines()
        .enumerate()
        .flat_map(|(i, line)| {
            fixture_names(line, allow)
                .into_iter()
                .map(move |what| (i + 1, what))
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Private ids.
// ---------------------------------------------------------------------------------------------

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

/// The kind of one hyphen-joined part of a ruling label.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    /// Starting with a lowercase letter, at least two long (capitals inside, `noSuchWord`,
    /// included).
    Word,
    /// One lowercase letter.
    Letter,
    /// Starting with a digit (`6c`, `2`).
    Digits,
    /// Starting with a capital (`TOOLS`, `U<nnn>`).
    Capital,
}

/// The end of a ledger ruling label at `at`: `T`, a task number and an optional lowercase
/// letter, or `DF`; then hyphen-joined parts of ASCII letters and digits. It is a label when
/// the first part is a lowercase word of two letters or more; when it is one letter or starts
/// with a digit and a lowercase part follows; when it is one or two capitals and digits
/// (`F<n>`, `AB<n>`); or when it holds a capital and any part follows. A lone capital part of
/// letters (`T5-XXL`, a text encoder) is not one.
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
    let mut parts: Vec<(Part, usize)> = Vec::new();
    let mut j = start;
    while s.get(j) == Some(&b'-') && s.get(j + 1).is_some_and(u8::is_ascii_alphanumeric) {
        let from = j + 1;
        let end = from
            + s[from..]
                .iter()
                .take_while(|b| b.is_ascii_alphanumeric())
                .count();
        let part = &s[from..end];
        let kind = if part[0].is_ascii_uppercase() {
            Part::Capital
        } else if part[0].is_ascii_digit() {
            Part::Digits
        } else if part.len() == 1 {
            Part::Letter
        } else {
            Part::Word
        };
        parts.push((kind, end));
        j = end;
    }
    let (first, first_end) = *parts.first()?;
    let lowercase_follows = parts[1..]
        .iter()
        .any(|(k, _)| matches!(k, Part::Word | Part::Letter));
    // One or two capitals and digits (`F<n>`, `AB<n>`): a ledger's numbered item, never a
    // model name.
    let first_part = &s[start + 1..first_end];
    let capitals = first_part
        .iter()
        .take_while(|b| b.is_ascii_uppercase())
        .count();
    let capital_numbered = (1..=2).contains(&capitals)
        && first_part.len() > capitals
        && first_part[capitals..].iter().all(u8::is_ascii_digit);
    let label = match first {
        Part::Word => true,
        Part::Letter | Part::Digits => lowercase_follows,
        Part::Capital => capital_numbered || parts.len() > 1,
    };
    label.then_some(j)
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
    /// A quantization: `Q` and 2 to 8 and, after spaces, one of these whole words (case
    /// ignored).
    Quantization(&'static [&'static str]),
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
    // P-H3-Image, an image model ComfyUI supports.
    LookAlike::Exact("P-H3"),
    // A quarter of a year (`Q3 2026`).
    LookAlike::Quarter,
    // A model quantization (`Q8 GGUF`, `Q4 quant`, `Q5 quantized`).
    LookAlike::Quantization(&[
        "gguf",
        "quant",
        "quants",
        "quantized",
        "quantised",
        "quantization",
        "quantisation",
    ]),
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
        LookAlike::Quantization(words) => {
            let next = line[end..]
                .trim_start_matches([' ', '\t'])
                .split(|c: char| !c.is_ascii_alphanumeric())
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            matches!(id, "Q2" | "Q3" | "Q4" | "Q5" | "Q6" | "Q7" | "Q8")
                && words.contains(&next.as_str())
        }
    })
}

/// The private ids in one line, each once, in order of appearance ([`private_ids`]); with
/// `file_line`, one in double quotes is a code value (a test's malformed id), not a reference,
/// and is kept. A commit or tag message gets no such pass.
fn ids_in(line: &str, file_line: bool) -> Vec<String> {
    let s = line.as_bytes();
    let mut out: Vec<String> = Vec::new();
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
        if !s[i].is_ascii_uppercase() {
            i += 1;
            continue;
        }
        // After `_`, only a probe row in Markdown italics (`_R<nnn>_`) starts.
        let italic = prev == Some(b'_') && !i.checked_sub(2).is_some_and(|j| word_byte(s[j]));
        if prev.is_some_and(word_byte) && !italic {
            i += 1;
            continue;
        }
        let end = if italic {
            probe_row_end(s, i, prev)
        } else {
            ruling_label_end(s, i)
                .or_else(|| numbered_end(s, i, b"C-R", usize::MAX))
                .or_else(|| numbered_end(s, i, b"Q", 3))
                .or_else(|| finding_id_end(s, i, prev))
                .or_else(|| probe_row_end(s, i, prev))
        };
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
/// - ledger ruling labels: `T<n>-some-words` and the same after `DF` ([`ruling_label_end`]),
///   and plan 6c's: `6c`, a hyphen and lowercase words ([`plan_6c_label_end`]);
/// - `C-R<n>` rulings;
/// - question numbers: `Q` and one to three digits, as a whole word (`Q4_K_M`, a quantization,
///   is not one);
/// - review finding ids: a capital, a hyphen and a number (`N-<n>`, `B-<n>`; the letters are
///   in [`finding_id_end`]), `NF-<n>`, and lettered ones such as `A-RL<n>`;
/// - probe row ids in prose: `R`, `N`, `P` or `U` and three digits, ranges of them included
///   ([`probe_row_end`]).
///
/// A numbered id may end in a sub-item's letter (`<n>a`). Every id starts a word (no letter,
/// digit or `_` before it). One in double quotes is a code value, not a reference, so it is
/// kept; so is every public name on [`LOOK_ALIKES`]. Public ids are never matched: the plan
/// docs' rulings (`PDF-R<n>`, `P4c-R<n>`, any `<plan>-R<n>`), requirement ids (`QA-`, `ARCH-`,
/// `CORE-`, `APP-`, `AI-` and the rest: two or more letters before the hyphen) and the
/// roadmap's `N<n>` numbers (no hyphen, fewer than three digits).
pub fn private_ids(line: &str) -> Vec<String> {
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
fn message_id_findings(message: &str, place: &str, out: &mut Vec<Finding>) {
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

/// The private ids on added lines ([`patches`]' or a net diff's `added`), and in every whole
/// blob of `entries` (one with a NUL or a UTF-16 byte-order mark, [`read_whole`]), read in each
/// of its readings, as the other rules read them; such a blob's patch lines add nothing more.
fn id_lines(repo: &Path, entries: &[RawEntry], added: &[Added]) -> Result<Vec<IdLine>> {
    let mut blobs: Vec<String> = entries.iter().filter_map(|e| e.blob.clone()).collect();
    blobs.sort();
    blobs.dedup();
    let mut whole: HashMap<String, Vec<(usize, String, String, String)>> = HashMap::new();
    each_object(repo, &blobs, |sha, bytes| {
        if !read_whole(bytes) {
            return;
        }
        let mut hits: Vec<(usize, String, String, String)> = Vec::new();
        for (label, text) in readings(bytes) {
            for (n, line) in text.split('\n').enumerate() {
                for id in private_ids(line) {
                    if !hits.iter().any(|h| h.3 == id) {
                        hits.push((n + 1, label.clone(), line.to_string(), id));
                    }
                }
            }
        }
        whole.insert(sha.to_string(), hits);
    })?;
    let mut out = Vec::new();
    for e in entries {
        if let Some(hits) = e.blob.as_ref().and_then(|b| whole.get(b)) {
            for (n, label, text, id) in hits {
                out.push(IdLine {
                    commit: e.commit.clone(),
                    path: e.path.clone(),
                    line_no: *n,
                    text: text.clone(),
                    whole: Some(label.clone()),
                    ids: vec![id.clone()],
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

/// The private ids in the names of the files `entries` add or rename (a name is published as
/// much as a line), each as a finding placed like the other rules' file-name findings.
fn name_id_findings(
    entries: &[RawEntry],
    suffix: &dyn Fn(&str) -> String,
    deny: &Denylist,
) -> Vec<Finding> {
    let mut out = Vec::new();
    for e in entries.iter().filter(|e| e.named) {
        for id in ids_in(&e.path, false) {
            out.push(Finding {
                place: format!("{} (file name{})", redact(&e.path, deny), suffix(&e.commit)),
                what: What::PrivateId(id),
            });
        }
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
/// again is not one. The module's item 5 says why only the range.
fn range_id_findings(repo: &Path, base: &str, head: &str, deny: &Denylist) -> Result<Vec<Finding>> {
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
fn is_ancestor(repo: &Path, a: &str, b: &str) -> Result<bool> {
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
fn origin_main(repo: &Path) -> Result<Option<String>> {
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

/// The private ids a push publishes ([`scan_push`]): in the message (and `mergetag` headers)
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
fn push_id_findings(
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
// ---------------------------------------------------------------------------------------------
// Modes.
// ---------------------------------------------------------------------------------------------

/// What to scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// `<base>..<head>`, or a single revision for all of its history: every commit's added
    /// lines (against its first parent), its new and renamed paths, its headers, message and
    /// identities.
    Range(String),
    /// Every tracked file's path and content at a revision.
    Tree(String),
    /// Identities only, for `<base>..<head>` or a single revision's history: author and
    /// committer e-mails must be `*@users.noreply.github.com` or `noreply@github.com`;
    /// `Co-Authored-By:` and `Signed-off-by:` e-mails must be `noreply@anthropic.com` or
    /// `*@users.noreply.github.com`; tagger e-mails embedded in `mergetag` headers follow the
    /// author rule; author and committer names are checked against the denylist.
    Commits(String),
}

/// One ref from git's pre-push list that needs a scan. `remote_ref` is the name the remote
/// will show (`refs/heads/x`); `head` is the pushed object (a commit, or an annotated tag).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushScan {
    /// An existing remote ref whose old commit this repository has: the commits in
    /// `base..head`. `tips` (what the push destination currently has, as for a new branch) is
    /// left out of the private-id check only (item 5); the other rules read all of
    /// `base..head`.
    Range {
        remote_ref: String,
        base: String,
        head: String,
        tips: Vec<String>,
    },
    /// A new remote ref, or one whose old commit isn't here: the commits reachable from `head`
    /// that none of `exclude` (what the push destination currently has, from `git ls-remote`,
    /// limited to objects this repository has) reaches. Remote-tracking refs are never trusted:
    /// they can be stale.
    NewBranch {
        remote_ref: String,
        head: String,
        exclude: Vec<String>,
    },
}

/// `a..b` into git revisions (`b`, `^a`), both pinned to SHAs; a single revision is all of its
/// history. `a...b` and empty sides are refused.
fn range_revs(repo: &Path, spec: &str) -> Result<Vec<String>> {
    if spec.contains("...") {
        bail!("`{spec}`: give a range as <base>..<head>");
    }
    match spec.split_once("..") {
        Some((base, head)) => {
            if base.is_empty() || head.is_empty() {
                bail!("`{spec}`: give a range as <base>..<head>");
            }
            let base = resolve_commit(repo, base)?;
            let head = resolve_commit(repo, head)?;
            Ok(vec![head, format!("^{base}")])
        }
        None => Ok(vec![resolve_commit(repo, spec)?]),
    }
}

pub fn scan(repo: &Path, mode: &Mode, deny: &Denylist) -> Result<Vec<Finding>> {
    match mode {
        Mode::Tree(rev) => scan_tree(repo, rev, deny),
        Mode::Range(spec) => {
            let revs = range_revs(repo, spec)?;
            let mut found = scan_history(repo, &revs, deny, true)?;
            // `a..b` became `[b, ^a]`; a single revision gets no private-id check (item 5).
            if let [head, base] = &revs[..] {
                let base = base.trim_start_matches('^');
                found.extend(range_id_findings(repo, base, head, deny)?);
            }
            Ok(found)
        }
        Mode::Commits(spec) => scan_history(repo, &range_revs(repo, spec)?, deny, false),
    }
}

/// Findings in a pushed ref's name (`refs/heads/x`): path, e-mail and denylist rules. The name
/// is shown with every finding in it replaced by `***`.
pub fn ref_name_findings(name: &str, deny: &Denylist) -> Vec<Finding> {
    scan_line(name, deny)
        .into_iter()
        .map(|what| Finding {
            place: format!("pushed ref name {}", redact(name, deny)),
            what,
        })
        .collect()
}

/// The scan for one pushed ref: its name, the annotated tag it points at (if any), and its
/// commits ([`PushScan`]).
pub fn scan_push(repo: &Path, push: &PushScan, deny: &Denylist) -> Result<Vec<Finding>> {
    let (remote_ref, head) = match push {
        PushScan::Range {
            remote_ref, head, ..
        }
        | PushScan::NewBranch {
            remote_ref, head, ..
        } => (remote_ref, head),
    };
    let mut out = ref_name_findings(remote_ref, deny);
    tag_findings(repo, head, deny, &mut out)?;
    let head_commit = resolve_commit(repo, head)?;
    let checked = |shas: &[String]| -> Result<Vec<String>> {
        for sha in shas {
            if !is_sha(sha) {
                bail!("not an object id: `{}`", escape_controls(sha));
            }
        }
        Ok(shas.to_vec())
    };
    let (exclude, tips) = match push {
        PushScan::Range { base, tips, .. } => (vec![resolve_commit(repo, base)?], checked(tips)?),
        PushScan::NewBranch { exclude, .. } => (checked(exclude)?, Vec::new()),
    };
    let mut revs = vec![head_commit.clone()];
    revs.extend(exclude.iter().map(|sha| format!("^{sha}")));
    out.extend(scan_history(repo, &revs, deny, true)?);
    // The private ids (item 5), commit by commit: a pushed branch is public at once. What any
    // of the remote's tips holds is public already, and so is what this clone's origin/main
    // holds (main is never rewound: a push that moves it backward is refused), for new and
    // existing branches alike: the remote's tips this clone has may not include main's newest.
    // A stale origin/main leaves out less, never more.
    let main = origin_main(repo)?;
    let mut public = exclude.clone();
    for sha in tips.iter().chain(main.iter()) {
        if !public.contains(sha) {
            public.push(sha.clone());
        }
    }
    // A push that rewrites the remote's history (a reword, a rebase): what the replaced commits
    // (the remote's old tip, not the new head, not origin/main) added is public already.
    let replaced = match push {
        PushScan::Range { .. } if !is_ancestor(repo, &exclude[0], &head_commit)? => {
            let mut gone = vec![exclude[0].clone(), format!("^{head_commit}")];
            gone.extend(main.iter().map(|m| format!("^{m}")));
            Some(gone)
        }
        _ => None,
    };
    // A pushed branch's or tag's name is public too.
    for id in ids_in(remote_ref, false) {
        out.push(Finding {
            place: format!("pushed ref name {}", redact(remote_ref, deny)),
            what: What::PrivateId(id),
        });
    }
    out.extend(push_id_findings(
        repo,
        &head_commit,
        &public,
        replaced.as_deref(),
        deny,
    )?);
    Ok(out)
}

/// One header of a git object: its key (the text before the first space), its value (the text
/// after it, continuation lines joined with `\n`), and the whole header as written (the key,
/// the value and the continuation lines, joined with `\n`), which is what the line rules read
/// (ruling R37: a key is scanned like any other text).
struct Header {
    key: String,
    value: String,
    whole: String,
}

/// The headers of a git object (`commit` or `tag`) and its message. A header's continuation
/// lines (starting with a space) are joined to it with `\n`, without the space; a continuation
/// line with no header before it is a header of its own (with an empty key), so it is scanned
/// too.
fn parse_object(text: &str) -> (Vec<Header>, String) {
    let (head, message) = text.split_once("\n\n").unwrap_or((text, ""));
    let mut headers: Vec<Header> = Vec::new();
    for line in head.split('\n') {
        if let Some(cont) = line.strip_prefix(' ')
            && let Some(last) = headers.last_mut()
        {
            for part in [&mut last.value, &mut last.whole] {
                part.push('\n');
                part.push_str(cont);
            }
            continue;
        }
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        headers.push(Header {
            key: key.to_string(),
            value: value.to_string(),
            whole: line.to_string(),
        });
    }
    (headers, message.to_string())
}

/// Header keys git writes. Only these are ever printed; any other key could be anything (an
/// address, a path, a denylist entry), so it is named by its position instead (ruling R37).
const STANDARD_HEADERS: [&str; 12] = [
    "tree",
    "parent",
    "author",
    "committer",
    "tagger",
    "encoding",
    "gpgsig",
    "gpgsig-sha256",
    "mergetag",
    "object",
    "type",
    "tag",
];

/// How a finding names the header at 1-based position `index`: `gpgsig header` for a standard
/// key ([`STANDARD_HEADERS`]), `header #4` for any other. The key's own text is never printed.
fn header_label(key: &str, index: usize) -> String {
    match STANDARD_HEADERS.iter().find(|k| **k == key) {
        Some(k) => format!("{k} header"),
        None => format!("header #{index}"),
    }
}

/// `Name <email> <time> <zone>` into the e-mail and the rest of the line (the name and anything
/// after `>`, joined by a space). Without `<` the whole line is the rest.
fn split_ident(ident: &str) -> (String, String) {
    match ident.split_once('<') {
        Some((name, rest)) => match rest.split_once('>') {
            Some((email, after)) => (email.to_string(), format!("{name} {after}")),
            None => (rest.to_string(), name.to_string()),
        },
        None => (String::new(), ident.to_string()),
    }
}

/// Which identity an ident header is, for its finding.
#[derive(Clone, Copy)]
enum Role {
    Author,
    Committer,
    Tagger,
}

/// An ident header (`author`, `committer`, `tagger`): the e-mail must be a GitHub no-reply
/// address and must not hold a denylist entry; the rest of the line (the name, anything after
/// `>`, continuation lines) gets the line rules (ruling R35).
fn ident_findings(value: &str, role: Role, place: &str, deny: &Denylist, out: &mut Vec<Finding>) {
    let (email, rest) = split_ident(value);
    if !is_github_no_reply(&email) {
        let m = mask_address(&email);
        out.push(Finding {
            place: place.to_string(),
            what: match role {
                Role::Author => What::AuthorEmail(m),
                Role::Committer => What::CommitterEmail(m),
                Role::Tagger => What::TaggerEmail(m),
            },
        });
    }
    // The address itself gets the path and denylist rules: a no-reply address can still hold
    // a profile path or an entry (a path before `@users.noreply.github.com`; R37, M1).
    for what in scan_line_rule(&email, deny, EmailRule::Off) {
        out.push(Finding {
            place: format!("{place} e-mail"),
            what,
        });
    }
    for line in rest.split('\n') {
        for what in scan_line(line, deny) {
            out.push(Finding {
                place: format!("{place} line"),
                what,
            });
        }
    }
}

/// The whole header (key, value and continuation lines), each line with the line rules. The
/// place names the header by [`header_label`], never by its key's text.
fn header_findings(
    header: &Header,
    index: usize,
    place: &str,
    deny: &Denylist,
    out: &mut Vec<Finding>,
) {
    for line in header.whole.split('\n') {
        for what in scan_line(line, deny) {
            out.push(Finding {
                place: format!("{place} {}", header_label(&header.key, index)),
                what,
            });
        }
    }
}

/// `true` when `value` is a well-formed object id as git writes it (40 or 64 lowercase hex
/// digits), the only thing `tree`, `parent` and `object` headers may hold unscanned.
fn is_object_id(value: &str) -> bool {
    (value.len() == 40 || value.len() == 64)
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// `true` when `value` is a well-formed object type, the only thing a `type` header may hold
/// unscanned.
fn is_object_type(value: &str) -> bool {
    matches!(value, "commit" | "tree" | "blob" | "tag")
}

/// Every message line (nothing is ever skipped: a signature block is scanned too, ruling R35),
/// with its 1-based number.
fn message_lines(message: &str) -> impl Iterator<Item = (usize, &str)> {
    message.lines().enumerate().map(|(n, l)| (n + 1, l))
}

/// Findings in one tag object's text: the tagger (identity rules), every header except a
/// well-formed `object` or `type` (line rules), and the message (line rules). `place` names the
/// tag (`tag abc1234`, or `commit abc1234 mergetag`). The tagger is always checked; the rest
/// only with `content`. Returns the tagged object when it is itself a tag.
fn tag_text_findings(
    text: &str,
    place: &str,
    deny: &Denylist,
    content: bool,
    out: &mut Vec<Finding>,
) -> Option<String> {
    let (headers, message) = parse_object(text);
    let mut object = None;
    let mut is_tag = false;
    for (i, h) in headers.iter().enumerate() {
        let value = &h.value;
        match h.key.as_str() {
            "object" if is_object_id(value) => object = Some(value.clone()),
            "type" if is_object_type(value) => is_tag = value == "tag",
            "tagger" => ident_findings(value, Role::Tagger, &format!("{place} tagger"), deny, out),
            _ if content => header_findings(h, i + 1, place, deny, out),
            _ => {}
        }
    }
    if content {
        message_findings(&message, place, deny, true, false, out);
    }
    if is_tag { object } else { None }
}

/// Findings in the annotated tag `sha` (and any tag it points at). Nothing for a commit.
fn tag_findings(repo: &Path, sha: &str, deny: &Denylist, out: &mut Vec<Finding>) -> Result<()> {
    let mut cur = sha.to_string();
    for _ in 0..16 {
        if !is_sha(&cur) {
            bail!("not an object id: `{}`", escape_controls(&cur));
        }
        let kind = git(repo, &["cat-file", "-t", &cur])?;
        if String::from_utf8_lossy(&kind).trim() != "tag" {
            return Ok(());
        }
        let raw = git(repo, &["cat-file", "tag", &cur])?;
        let raw = String::from_utf8_lossy(&raw);
        let place = format!("tag {}", short(&cur));
        // A pushed tag's message is public at once, as a commit's is (item 5).
        message_id_findings(&parse_object(&raw).1, &place, out);
        match tag_text_findings(&raw, &place, deny, true, out) {
            Some(next) => cur = next,
            None => return Ok(()),
        }
    }
    bail!("tag {} nests too deeply", short(sha))
}

fn path_findings(path: &str, suffix: &str, deny: &Denylist, out: &mut Vec<Finding>) {
    for what in scan_line(path, deny) {
        out.push(Finding {
            place: format!("{} (file name{suffix})", redact(path, deny)),
            what,
        });
    }
}

fn scan_tree(repo: &Path, rev: &str, deny: &Denylist) -> Result<Vec<Finding>> {
    let commit = resolve_commit(repo, rev)?;
    let listing = git(repo, &["ls-tree", "-r", "-z", "--full-tree", &commit, "--"])?;
    let listing = String::from_utf8_lossy(&listing);
    let mut out = Vec::new();
    let mut blobs: Vec<String> = Vec::new();
    let mut path_of: HashMap<String, Vec<String>> = HashMap::new();
    for entry in listing.split('\0').filter(|e| !e.is_empty()) {
        let (meta, path) = entry.split_once('\t').with_context(|| {
            format!("git ls-tree: unexpected entry `{}`", escape_controls(entry))
        })?;
        let fields: Vec<&str> = meta.split_whitespace().collect();
        let [_mode, kind, sha] = fields[..] else {
            bail!("git ls-tree: unexpected entry `{}`", escape_controls(meta));
        };
        let path = normalize_path(path);
        path_findings(&path, "", deny, &mut out);
        // Submodule entries (`commit`) have no blob here; their path is all there is.
        if kind == "blob" {
            let paths = path_of.entry(sha.to_string()).or_default();
            if paths.is_empty() {
                blobs.push(sha.to_string());
            }
            paths.push(path);
        }
    }
    let allow = fixture_allow_list(repo, &commit)?;
    let mut content = Vec::new();
    each_object(repo, &blobs, |sha, bytes| {
        let hits = blob_findings(bytes, deny);
        for path in &path_of[sha] {
            let shown = redact(path, deny);
            for hit in &hits {
                content.push(Finding {
                    place: hit.place(&shown, ""),
                    what: hit.what.clone(),
                });
            }
            if is_recorded_fixture(path) {
                for (line, what) in fixture_findings(bytes, &allow) {
                    content.push(Finding {
                        place: format!("{shown}:{line}"),
                        what,
                    });
                }
            }
        }
    })?;
    out.extend(content);
    Ok(out)
}

fn is_sha(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `git log` over `revs`, which are passed on stdin (`--stdin`), never as arguments.
fn git_log(repo: &Path, revs: &[String], extra: &[&str]) -> Result<Vec<u8>> {
    let mut args = vec![
        "log",
        "--no-color",
        "--no-show-signature",
        "--no-notes",
        "--encoding=UTF-8",
    ];
    args.extend_from_slice(extra);
    args.extend(["--stdin", "--"]);
    let input: String = revs.iter().map(|r| format!("{r}\n")).collect();
    git_stdin(repo, &args, input)
}

/// The commit ids in `revs` (`git rev-list --stdin`), newest first.
fn commit_ids(repo: &Path, revs: &[String]) -> Result<Vec<String>> {
    let input: String = revs.iter().map(|r| format!("{r}\n")).collect();
    let out = git_stdin(repo, &["rev-list", "--stdin", "--"], input)?;
    String::from_utf8_lossy(&out)
        .lines()
        .map(|l| {
            let sha = l.trim();
            if is_sha(sha) {
                Ok(sha.to_string())
            } else {
                bail!("git rev-list: unexpected line `{}`", escape_controls(sha))
            }
        })
        .collect()
}

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

/// `true` for a `Co-Authored-By:` or `Signed-off-by:` line.
fn is_trailer(line: &str) -> bool {
    let l = line.trim_start().to_ascii_lowercase();
    ["co-authored-by", "signed-off-by"].iter().any(|t| {
        l.strip_prefix(t)
            .is_some_and(|rest| rest.trim_start().starts_with(':'))
    })
}

fn trailer_email_allowed(addr: &str) -> bool {
    let a = addr.to_ascii_lowercase();
    a == "noreply@anthropic.com" || (is_github_no_reply(&a) && a != "noreply@github.com")
}

/// Findings in one raw commit object (`git cat-file commit`), with `content` (`--range`) or
/// identities only (`--commits`). Nothing is skipped except well-formed object ids (ruling
/// R35):
///
/// - `author` and `committer`: the identity rules ([`ident_findings`]), always;
/// - `mergetag`: the embedded tag, as a tag ([`tag_text_findings`]; its tagger always gets the
///   identity rules);
/// - `tree` and `parent` holding a well-formed id: skipped; anything else in them, `gpgsig`,
///   `gpgsig-sha256`, `encoding` and every unknown header: the line rules, with `content`;
/// - the message: trailers always get the trailer rule; with `content`, every line gets the
///   line rules (trailer addresses are judged by the trailer rule only).
fn commit_findings(sha: &str, raw: &str, deny: &Denylist, content: bool, out: &mut Vec<Finding>) {
    let id = short(sha);
    let place = format!("commit {id}");
    let (headers, message) = parse_object(raw);
    for (i, h) in headers.iter().enumerate() {
        let value = &h.value;
        match h.key.as_str() {
            "tree" | "parent" if is_object_id(value) => {}
            "author" => ident_findings(value, Role::Author, &format!("{place} author"), deny, out),
            "committer" => ident_findings(
                value,
                Role::Committer,
                &format!("{place} committer"),
                deny,
                out,
            ),
            "mergetag" => {
                tag_text_findings(value, &format!("{place} mergetag"), deny, content, out);
            }
            _ if content => header_findings(h, i + 1, &place, deny, out),
            _ => {}
        }
    }
    message_findings(&message, &place, deny, content, true, out);
}

/// Findings in a commit or tag message. Every line is read; nothing is skipped (R35). A
/// message with a NUL (one stored as UTF-16, `encoding UTF-16LE`) is also read in the four
/// UTF-16 readings, as a blob is ([`UTF16_READINGS`]), with printable-only addresses there;
/// those findings are kept once per kind. With `trailers`, `Co-Authored-By:` and
/// `Signed-off-by:` addresses get the trailer rule (always); with `content`, every line gets
/// the line rules (a trailer's addresses only the trailer rule).
fn message_findings(
    message: &str,
    place: &str,
    deny: &Denylist,
    content: bool,
    trailers: bool,
    out: &mut Vec<Finding>,
) {
    let mut readings: Vec<(Option<&'static str>, String)> = vec![(None, message.to_string())];
    if message.contains('\0') {
        let bytes = message.as_bytes();
        for (reading, le, start) in UTF16_READINGS {
            readings.push((
                Some(reading),
                decode_utf16(&bytes[start.min(bytes.len())..], le),
            ));
        }
    }
    let mut wide_seen: HashSet<LineHit> = HashSet::new();
    for (reading, text) in &readings {
        let label = reading.map(|r| format!(" ({r})")).unwrap_or_default();
        let rule = if reading.is_some() {
            EmailRule::Printable
        } else {
            EmailRule::Normal
        };
        for (n, line) in message_lines(text) {
            let trailer = trailers && is_trailer(line);
            let mut found = Vec::new();
            if trailer {
                for m in all_emails(line) {
                    let addr = &line[m.local_start..m.end];
                    if !trailer_email_allowed(addr) {
                        found.push(LineHit {
                            what: What::TrailerEmail(mask_address(addr)),
                            raw: raw_key(3, addr),
                        });
                    }
                }
            }
            if content {
                let rule = if trailer { EmailRule::Off } else { rule };
                found.extend(scan_line_hits(line, deny, rule));
            }
            for hit in found {
                // The UTF-16 readings overlap: one finding per kind and raw match (R37, M3).
                if reading.is_some() && !wide_seen.insert(hit.clone()) {
                    continue;
                }
                out.push(Finding {
                    place: format!("{place} message line {n}{label}"),
                    what: hit.what,
                });
            }
        }
    }
}

/// A file a commit's patch touches: the commit, the new path and its blob, if it has one.
struct RawEntry {
    commit: String,
    path: String,
    blob: Option<String>,
    /// The commit adds, renames or copies the file: its name is new.
    named: bool,
}

/// Parses one `--raw` line (without `-z`): `:<mode> <mode> <sha> <sha> <status>\t<path>[\t<path>]`.
fn parse_raw_line(commit: &str, line: &str) -> Result<Option<RawEntry>> {
    let (meta, paths) = line
        .split_once('\t')
        .with_context(|| format!("git log --raw: unexpected line `{}`", escape_controls(line)))?;
    let fields: Vec<&str> = meta.trim_start_matches(':').split_whitespace().collect();
    let [_old_mode, new_mode, _old_sha, new_sha, status] = fields[..] else {
        bail!("git log --raw: unexpected line `{}`", escape_controls(line));
    };
    if status.starts_with('D') {
        return Ok(None);
    }
    let path = paths
        .split('\t')
        .next_back()
        .map(unquote_path)
        .map(|p| normalize_path(&p))
        .context("git log --raw: no path")?;
    // Submodule entries (160000) have no blob in this repository.
    let blob = (new_mode != "160000" && is_sha(new_sha)).then(|| new_sha.to_string());
    Ok(Some(RawEntry {
        commit: commit.to_string(),
        path,
        blob,
        named: ["A", "R", "C"].iter().any(|k| status.starts_with(k)),
    }))
}

/// `+c` from `@@ -a,b +c,d @@`.
fn hunk_new_start(line: &str) -> Result<usize> {
    line.split_whitespace()
        .find_map(|t| t.strip_prefix('+'))
        .and_then(|t| t.split(',').next())
        .and_then(|n| n.parse().ok())
        .with_context(|| {
            format!(
                "git log -p: unexpected hunk header `{}`",
                escape_controls(line)
            )
        })
}

/// One added line of a commit's patch.
struct Added {
    commit: String,
    path: String,
    blob: Option<String>,
    line_no: usize,
    text: String,
}

/// Where the patch parser is.
enum PatchFile {
    /// Before a file's `+++` header (or between files).
    Unknown,
    /// A file that is deleted (`+++ /dev/null`): its hunks add nothing.
    Deleted,
    /// A file with a new side.
    Path(String),
}

/// The raw entries and added lines of every commit in `revs`, each against its first parent.
fn patches(repo: &Path, revs: &[String]) -> Result<(Vec<RawEntry>, Vec<Added>)> {
    let raw = git_log(
        repo,
        revs,
        &[
            "--format=%x01%H",
            "--raw",
            "-p",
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
            "--root",
            "--diff-merges=first-parent",
            "--src-prefix=a/",
            "--dst-prefix=b/",
        ],
    )?;
    parse_patches(&String::from_utf8_lossy(&raw))
}

/// The raw entries and added lines of `git log --format=%x01%H --raw -p` output (or of a
/// `git diff --raw -p` with a `\x01<commit>` line put before it).
fn parse_patches(text: &str) -> Result<(Vec<RawEntry>, Vec<Added>)> {
    let mut entries: Vec<RawEntry> = Vec::new();
    let mut added = Vec::new();
    let mut commit = String::new();
    let mut blob_of: HashMap<String, Option<String>> = HashMap::new();
    let mut file = PatchFile::Unknown;
    let mut next_line: Option<usize> = None;
    for line in text.split('\n') {
        if let Some(n) = next_line.as_mut() {
            if let Some(content) = line.strip_prefix('+') {
                if let PatchFile::Path(path) = &file {
                    added.push(Added {
                        commit: commit.clone(),
                        blob: blob_of.get(path).cloned().flatten(),
                        path: path.clone(),
                        line_no: *n,
                        text: content.to_string(),
                    });
                }
                *n += 1;
                continue;
            }
            if line.starts_with('-') || line.starts_with('\\') {
                continue;
            }
            next_line = None;
        }
        if let Some(sha) = line.strip_prefix('\u{1}') {
            if !is_sha(sha) {
                bail!("git log: unexpected commit id `{}`", escape_controls(sha));
            }
            commit = sha.to_string();
            blob_of.clear();
            file = PatchFile::Unknown;
        } else if line.starts_with(':') {
            if let Some(e) = parse_raw_line(&commit, line)? {
                blob_of.insert(e.path.clone(), e.blob.clone());
                entries.push(e);
            }
        } else if line.starts_with("diff --git ") {
            file = PatchFile::Unknown;
        } else if let Some(rest) = line.strip_prefix("+++ ") {
            let p = unquote_path(rest);
            file = if p == "/dev/null" {
                PatchFile::Deleted
            } else {
                match p.strip_prefix("b/") {
                    Some(path) => PatchFile::Path(normalize_path(path)),
                    None => bail!("git log -p: unexpected header `{}`", escape_controls(line)),
                }
            };
        } else if line.starts_with("@@") {
            if let PatchFile::Unknown = file {
                bail!("git log -p: a hunk without a file");
            }
            next_line = Some(hunk_new_start(line)?);
        }
    }
    Ok((entries, added))
}

fn scan_history(
    repo: &Path,
    revs: &[String],
    deny: &Denylist,
    content: bool,
) -> Result<Vec<Finding>> {
    let mut out = Vec::new();
    // Each commit object as git stores it, so no header is missed.
    let ids = commit_ids(repo, revs)?;
    let mut raw: HashMap<String, String> = HashMap::new();
    each_object(repo, &ids, |sha, bytes| {
        raw.insert(sha.to_string(), String::from_utf8_lossy(bytes).into_owned());
    })?;
    for sha in &ids {
        commit_findings(sha, &raw[sha], deny, content, &mut out);
    }
    if !content {
        return Ok(out);
    }
    let (entries, added) = patches(repo, revs)?;
    for e in &entries {
        path_findings(
            &e.path,
            &format!(", commit {}", short(&e.commit)),
            deny,
            &mut out,
        );
    }
    // A blob with a NUL anywhere or a UTF-16 byte-order mark ([`read_whole`], the same test as
    // `--tree`'s) is scanned whole, in every reading ([`blob_findings`]); its patch lines add
    // nothing more. Every other blob is plain text: its added lines are read.
    let mut blobs: Vec<String> = entries.iter().filter_map(|e| e.blob.clone()).collect();
    blobs.sort();
    blobs.dedup();
    let mut whole: HashMap<String, Vec<BlobHit>> = HashMap::new();
    each_object(repo, &blobs, |sha, bytes| {
        if read_whole(bytes) {
            whole.insert(sha.to_string(), blob_findings(bytes, deny));
        }
    })?;
    for e in &entries {
        if let Some(hits) = e.blob.as_ref().and_then(|b| whole.get(b)) {
            let shown = redact(&e.path, deny);
            let suffix = format!(", commit {}", short(&e.commit));
            for hit in hits {
                out.push(Finding {
                    place: hit.place(&shown, &suffix),
                    what: hit.what.clone(),
                });
            }
        }
    }
    // The recorded fixtures' added lines are judged by the allow-list of the head commit.
    let allow = match revs.first() {
        Some(head) if added.iter().any(|a| is_recorded_fixture(&a.path)) => {
            fixture_allow_list(repo, head)?
        }
        _ => AllowList::default(),
    };
    for a in &added {
        let shown = redact(&a.path, deny);
        if is_recorded_fixture(&a.path) {
            for what in fixture_names(&a.text, &allow) {
                out.push(Finding {
                    place: format!("{shown}:{} (commit {})", a.line_no, short(&a.commit)),
                    what,
                });
            }
        }
        if a.blob.as_ref().is_some_and(|b| whole.contains_key(b)) {
            continue;
        }
        for what in scan_line(&a.text, deny) {
            out.push(Finding {
                place: format!("{shown}:{} (commit {})", a.line_no, short(&a.commit)),
                what,
            });
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// CLI glue.
// ---------------------------------------------------------------------------------------------

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `lil dev privacy-scan`: exit 0 when nothing is found, 1 with findings, 2 when it couldn't
/// scan (no denylist, a git error). `ref_name` (CI's pushed ref) is scanned too.
pub fn run(mode: Mode, ref_name: Option<&str>) -> i32 {
    let deny = match real_denylist() {
        Ok(d) => d,
        Err(m) => {
            eprintln!("lil dev privacy-scan: {m}");
            return 2;
        }
    };
    for w in deny.warnings() {
        eprintln!("lil dev privacy-scan: warning: {w}");
    }
    let repo = match super::root::repo_root() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("lil dev privacy-scan: couldn't scan, so nothing is passed: {e}");
            return 2;
        }
    };
    let scanned = scan(&repo, &mode, &deny).map(|found| {
        let mut all = ref_name.map_or_else(Vec::new, |n| ref_name_findings(n, &deny));
        all.extend(found);
        all
    });
    match scanned {
        Err(e) => {
            eprintln!(
                "lil dev privacy-scan: couldn't scan, so nothing is passed: {}",
                one_line(&format!("{e:#}"))
            );
            2
        }
        Ok(found) if found.is_empty() => {
            println!("Privacy scan (QA-086): nothing personal found.");
            0
        }
        Ok(found) => {
            for f in &found {
                println!("{f}");
            }
            println!(
                "Privacy scan (QA-086): {} finding(s). Nothing personal may enter the repository: remove or replace each one.",
                found.len()
            );
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dev::spec_tests::workspace_root;
    use std::path::PathBuf;
    use std::process::Command;

    // Test vectors are assembled at run time, so this file itself stays clean under
    // `lil dev privacy-scan --tree` (its own source is public too).

    /// The profile folder's name, split so the source never spells a profile path.
    fn u() -> String {
        ["Us", "ers"].concat()
    }

    /// `local` + at-sign + `domain`.
    fn mail(local: &str, domain: &str) -> String {
        format!("{local}{}{domain}", '@')
    }

    fn deny(text: &str) -> Denylist {
        Denylist::parse(text).expect("test denylist")
    }

    fn none() -> Denylist {
        deny("zz-unused-entry-zz")
    }

    fn paths_in(line: &str) -> usize {
        scan_line(line, &none())
            .iter()
            .filter(|w| matches!(w, What::ProfilePath(_)))
            .count()
    }

    fn emails_in(line: &str) -> usize {
        scan_line(line, &none())
            .iter()
            .filter(|w| matches!(w, What::Email(_)))
            .count()
    }

    // ---- user-profile paths ----------------------------------------------------------------

    #[test] // spec: QA-086
    fn every_profile_path_form_is_blocked() {
        let u = u();
        for line in [
            format!(r"C:\{u}\jdoe\AppData"),
            format!(r"C:\\{u}\\jdoe\\AppData"),
            format!(r"C:\\\\{u}\\\\jdoe"),
            format!("C:/{u}/jdoe/AppData"),
            format!("/c/{u}/jdoe/.cargo"),
            format!(r"\\?\C:\{u}\jdoe\x"),
            format!(r"d:\{}\jdoe", u.to_uppercase()),
            format!(r#"let p = "E:\{u}\jdoe";"#),
            format!("/mnt/c/{u}/jdoe/x"),
            format!("file:///C:/{u}/jdoe/x"),
            format!(r"C:\{u}\jdoe"),
            format!(r"C:\{u}\jdoe."),
        ] {
            assert_eq!(paths_in(&line), 1, "{line}");
        }
    }

    #[test] // spec: QA-086
    fn placeholder_profile_names_are_allowed() {
        let u = u();
        for seg in [
            "%USERPROFILE%",
            "%userprofile%",
            "<user>",
            "<name>",
            "<NAME>",
            "Fake",
            "FAKE",
            "fake",
            "runneradmin",
            "Public",
            "Default",
            "DEFAULT",
            "Fake.",
            "Default,",
        ] {
            for line in [
                format!(r"C:\{u}\{seg}\AppData"),
                format!("C:/{u}/{seg}"),
                format!("/c/{u}/{seg}/x"),
                format!(r"C:\\{u}\\{seg}\\x"),
            ] {
                assert_eq!(paths_in(&line), 0, "{line}");
            }
        }
        assert_eq!(
            paths_in(&format!(r"%USERPROFILE%\{}\reviewer", names::HOME_DIR)),
            0
        );
    }

    #[test] // spec: QA-086
    fn url_paths_and_partial_forms_are_not_profile_paths() {
        let u = u();
        let lu = u.to_lowercase();
        for line in [
            format!("GET /v1/{lu}/me/balance"),
            format!("https://api.example.com/v/{lu}/jdoe"),
            format!("https://example.com/{lu}/jdoe"),
            format!(r"C:\{u}"),
            format!(r"C:\{u}\"),
            format!(r#""C:\{u}\""#),
            format!(r"C:\{u}\ x"),
            format!(r"ab:\{u}\jdoe"),
            format!(r"C:\My{u}\jdoe"),
            format!(r"C:\{u}x\jdoe"),
            format!(r"C:\{u}\...\x"),
            format!(r"C:\{u}\*\AppData"),
        ] {
            assert_eq!(paths_in(&line), 0, "{line}");
        }
    }

    #[test] // spec: QA-086
    fn claude_settings_pattern_fragments_are_not_profile_paths() {
        // The quoted pattern strings in crates/lil-testkit/tests/claude_settings_patterns.rs.
        let lu = u().to_lowercase();
        let line =
            format!(r#"    for bad in [":\\\\{lu}", ":/{lu}/", "/c/{lu}/", "appdata", "@"] {{"#);
        assert_eq!(paths_in(&line), 0, "{line}");
        // And the file itself, as committed.
        let text = std::fs::read_to_string(
            workspace_root().join("crates/lil-testkit/tests/claude_settings_patterns.rs"),
        )
        .unwrap();
        for l in text.lines() {
            assert!(scan_line(l, &none()).is_empty(), "{l}");
        }
    }

    #[test] // spec: QA-086
    fn plan_task_17_placeholder_forms_are_allowed() {
        let u = u();
        let line = format!(
            r"Any `X:\{u}\<name>`, also written as `/x/{u}/<name>`, `C:\\{u}\\<name>` or `C:/{u}/<name>`, where"
        );
        assert_eq!(paths_in(&line), 0, "{line}");
    }

    // ---- e-mail addresses --------------------------------------------------------------------

    #[test] // spec: QA-086
    fn ordinary_email_addresses_are_blocked() {
        for line in [
            mail("jdoe", "uni.edu"),
            mail("x", "gmail.com"),
            format!("Author: J Doe <{}>", mail("j.doe+tag", "mail.school.edu")),
            format!("mailto:{}", mail("x", "gmail.com")),
            format!("({})", mail("someone", "company.co.uk")),
        ] {
            assert_eq!(emails_in(&line), 1, "{line}");
        }
    }

    #[test] // spec: QA-086
    fn no_reply_test_domain_and_remote_forms_are_allowed() {
        for line in [
            mail("12345+someone", "users.noreply.github.com"),
            mail("noreply", "github.com"),
            mail("noreply", "anthropic.com"),
            format!(
                "Co-Authored-By: Claude <{}>",
                mail("noreply", "anthropic.com")
            ),
            mail("git", "github.com"),
            mail("GIT", "GitHub.com"),
            mail("x", "host.invalid"),
            mail("x", "a.example"),
            mail("x", "a.test"),
            mail("x", "example.com"),
            mail("x", "sub.example.org"),
            mail("x", "example.net"),
            format!("https://{}/o/r", mail("token", "github.com")),
            format!("https://user:{}/x", mail("pw", "host.com")),
            format!("ssh://{}:22/o/r", mail("git", "github.com")),
            format!("{}:o/r", mail("evil", "github.com")),
            "uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1".into(),
            "tool: cargo-nextest@0.9.146,cargo-deny@0.20.2".into(),
            "react@18.3.1".into(),
            "a @ b.com".into(),
        ] {
            assert_eq!(emails_in(&line), 0, "{line}");
        }
    }

    #[test] // spec: QA-086
    fn merge_rs_test_urls_are_allowed() {
        let text =
            std::fs::read_to_string(workspace_root().join("crates/lil-cli/src/dev/merge.rs"))
                .unwrap();
        for l in text.lines() {
            assert!(scan_line(l, &none()).is_empty(), "{l}");
        }
    }

    #[test] // spec: QA-086
    fn findings_mask_the_name_and_the_local_part() {
        let u = u();
        let line = format!(r"see C:\{u}\jdoe\AppData and {}", mail("jdoe", "uni.edu"));
        let found = scan_line(&line, &none());
        assert_eq!(found.len(), 2, "{found:?}");
        for w in &found {
            let shown = format!(
                "{}",
                Finding {
                    place: "f.txt:1".into(),
                    what: w.clone()
                }
            );
            assert!(!shown.contains("jdoe"), "{shown}");
            assert!(!shown.contains("uni"), "{shown}");
            assert!(shown.contains("j***"), "{shown}");
        }
    }

    // ---- the denylist ------------------------------------------------------------------------

    #[test] // spec: QA-086
    fn denylist_parses_entries_and_numbers_them() {
        let d = deny("# comment\n\n  Quokka-Zebra-77  \r\nsecond\n");
        let hits = scan_line("a quokka-zebra-77 b SECOND", &d);
        assert_eq!(hits, vec![What::Denylist(1), What::Denylist(2)]);
    }

    #[test] // spec: QA-086
    fn missing_or_empty_denylist_refuses() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("privacy-denylist.txt");
        assert_eq!(
            load_denylist(None, &[&missing]),
            Err(MISSING_DENYLIST.to_string())
        );
        assert_eq!(load_denylist(None, &[]), Err(MISSING_DENYLIST.to_string()));
        // Present but with no entries: refused too.
        std::fs::write(&missing, "# nothing yet\n\n").unwrap();
        assert!(load_denylist(None, &[&missing]).is_err());
        for env in ["", "\n# c\n"] {
            assert!(load_denylist(Some(env.into()), &[]).is_err());
        }
        // The environment variable comes first (CI), so the file isn't needed then.
        let tmp2 = tempfile::tempdir().unwrap();
        let absent = tmp2.path().join("nope.txt");
        assert!(load_denylist(Some("entry".into()), &[&absent]).is_ok());
        // And a file with an entry loads.
        std::fs::write(&missing, "# c\nentry\n").unwrap();
        assert!(load_denylist(None, &[&missing]).is_ok());
    }

    /// The 1-based entry numbers `d` finds in `text`; entries are never shown.
    fn hits_of(d: &Result<Denylist, String>, text: &str) -> Vec<usize> {
        d.as_ref().expect("a denylist").hits(text)
    }

    /// `<profile>\<home>\privacy-denylist.txt` with `text`.
    fn write_denylist(profile: &Path, text: &str) {
        let f = denylist_file_in(profile);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, text).unwrap();
    }

    fn load_from(env: Option<&str>, profile: &Path) -> Result<Denylist, String> {
        let file = denylist_file_in(profile);
        load_denylist(env.map(Into::into), &[&file])
    }

    #[test] // spec: QA-086
    fn denylist_file_is_in_the_home_folder() {
        let profile = Path::new(r"C:\Users\Fake");
        assert_eq!(
            denylist_file_in(profile),
            profile.join(names::HOME_DIR).join("privacy-denylist.txt")
        );
    }

    #[test] // spec: QA-086
    fn denylist_env_comes_before_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        write_denylist(tmp.path(), "file-entry\n");
        let d = load_from(Some("env-entry"), tmp.path());
        assert_eq!(hits_of(&d, "env-entry"), vec![1]);
        assert!(hits_of(&d, "file-entry").is_empty());
        // A value that isn't UTF-8 is an error naming the variable.
        use std::os::windows::ffi::OsStringExt;
        let e = load_denylist(Some(OsString::from_wide(&[0xD800])), &[]).unwrap_err();
        assert!(e.contains(names::DENYLIST_ENV), "{e}");
    }

    #[test] // spec: QA-086
    fn denylist_file_is_read_without_the_env() {
        let tmp = tempfile::tempdir().unwrap();
        write_denylist(tmp.path(), "file-entry\n");
        let d = load_from(None, tmp.path());
        assert_eq!(hits_of(&d, "file-entry"), vec![1]);
        // The file that exists is the denylist: an empty one is refused.
        write_denylist(tmp.path(), "# nothing yet\n");
        assert_eq!(
            load_from(None, tmp.path()).err(),
            Some(EMPTY_DENYLIST.to_string())
        );
    }

    /// RN4: an unset or blank variable is not a source; the file is tried.
    #[test] // spec: QA-086
    fn blank_env_falls_through_to_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        write_denylist(tmp.path(), "file-entry\n");
        for blank in ["", " ", "\n", " \r\n\t \n"] {
            let d = load_from(Some(blank), tmp.path());
            assert_eq!(hits_of(&d, "file-entry"), vec![1], "{blank:?}");
        }
        // A blank variable and no file: still a refusal.
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(
            load_from(Some(" "), empty.path()).err(),
            Some(MISSING_DENYLIST.to_string())
        );
    }

    #[test] // spec: QA-086
    fn comment_only_env_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        write_denylist(tmp.path(), "file-entry\n");
        for comments in ["# nothing yet", "\n# a\n\n# b\n", " \n# c\n"] {
            assert_eq!(
                load_from(Some(comments), tmp.path()).err(),
                Some(EMPTY_DENYLIST.to_string()),
                "{comments:?}"
            );
        }
    }

    #[test] // spec: QA-086
    fn no_denylist_anywhere_is_still_a_refusal() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(
            load_from(None, tmp.path()).err(),
            Some(MISSING_DENYLIST.to_string())
        );
        // An empty home folder holds no denylist.
        std::fs::create_dir_all(tmp.path().join(names::HOME_DIR)).unwrap();
        assert_eq!(
            load_from(None, tmp.path()).err(),
            Some(MISSING_DENYLIST.to_string())
        );
        // A folder where the file should be is an error, never a pass.
        std::fs::create_dir_all(denylist_file_in(tmp.path())).unwrap();
        assert!(load_from(None, tmp.path()).is_err());
    }

    // ---- git fixtures ------------------------------------------------------------------------

    struct Repo {
        _tmp: tempfile::TempDir,
        dir: PathBuf,
        empty: PathBuf,
    }

    const OK_EMAIL: &str = "12345+fixture@users.noreply.github.com";

    impl Repo {
        fn new() -> Repo {
            let tmp = tempfile::tempdir().unwrap();
            let empty = tmp.path().join("empty-gitconfig");
            std::fs::write(&empty, "").unwrap();
            let dir = tmp.path().join("repo");
            std::fs::create_dir_all(&dir).unwrap();
            let r = Repo {
                _tmp: tmp,
                dir,
                empty,
            };
            r.git(&["-c", "init.defaultBranch=main", "init", "-q"]);
            r.git(&["config", "user.name", "Fixture"]);
            r.git(&["config", "user.email", OK_EMAIL]);
            r.git(&["config", "commit.gpgsign", "false"]);
            r.git(&["config", "core.autocrlf", "false"]);
            r
        }

        fn cmd(&self, args: &[&str]) -> Command {
            let mut c = Command::new("git");
            c.arg("-C")
                .arg(&self.dir)
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", &self.empty)
                .env_remove("GIT_DIR")
                .env_remove("GIT_INDEX_FILE")
                .env_remove("GIT_WORK_TREE")
                .env_remove("GIT_AUTHOR_NAME")
                .env_remove("GIT_AUTHOR_EMAIL")
                .env_remove("GIT_COMMITTER_NAME")
                .env_remove("GIT_COMMITTER_EMAIL");
            c
        }

        fn git(&self, args: &[&str]) -> String {
            let out = self.cmd(args).output().expect("git must be installed");
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        }

        fn write(&self, name: &str, bytes: &[u8]) {
            let p = self.dir.join(name);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(p, bytes).unwrap();
        }

        /// Commits everything with `message` and returns the sha.
        fn commit(&self, message: &str) -> String {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "--allow-empty", "-m", message]);
            self.git(&["rev-parse", "HEAD"])
        }

        /// Commits everything as author `Someone <author>` and committer `Committer <committer>`.
        fn commit_as(&self, author: &str, committer: &str, message: &str) -> String {
            self.git(&["add", "-A"]);
            let out = self
                .cmd(&[
                    "commit",
                    "-q",
                    "--allow-empty",
                    "--author",
                    &format!("Someone <{author}>"),
                    "-m",
                    message,
                ])
                .env("GIT_COMMITTER_NAME", "Committer")
                .env("GIT_COMMITTER_EMAIL", committer)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            self.git(&["rev-parse", "HEAD"])
        }
    }

    fn rendered(found: &[Finding]) -> String {
        found
            .iter()
            .map(|f| f.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }

    // ---- --tree ------------------------------------------------------------------------------

    #[test] // spec: QA-086
    fn tree_mode_finds_nothing_on_a_clean_fixture() {
        let r = Repo::new();
        let u = u();
        r.write(
            "README.md",
            format!(
                "Keys live in %USERPROFILE%\\.lilith.\nExample: C:\\{u}\\<user>\\x\nContact {}\n",
                mail("noreply", "github.com")
            )
            .as_bytes(),
        );
        r.write("src/lib.rs", b"fn main() {}\n");
        r.write("assets/icon.bin", b"\x00\x01binary\x00");
        r.commit("initial");
        let found = scan(&r.dir, &Mode::Tree("HEAD".into()), &deny("quokka-zebra-77")).unwrap();
        assert!(found.is_empty(), "{}", rendered(&found));
    }

    #[test] // spec: QA-086
    fn tree_mode_reports_file_and_line() {
        let r = Repo::new();
        let u = u();
        r.write(
            "docs/notes.md",
            format!(
                "one\ntwo C:\\{u}\\jdoe\\x\nthree {}\n",
                mail("jdoe", "uni.edu")
            )
            .as_bytes(),
        );
        r.commit("initial");
        let found = scan(&r.dir, &Mode::Tree("HEAD".into()), &none()).unwrap();
        let places: Vec<&str> = found.iter().map(|f| f.place.as_str()).collect();
        assert_eq!(places, ["docs/notes.md:2", "docs/notes.md:3"], "{found:?}");
    }

    #[test] // spec: QA-086
    fn denylist_hit_is_reported_without_the_text() {
        let r = Repo::new();
        r.write("notes.txt", b"one\ntwo\nthe Quokka-Zebra-77 line\n");
        r.write("quokka-zebra-77-dir/a.txt", b"clean\n");
        r.commit("initial");
        let d = deny("# private\nalpha-entry\nQUOKKA-ZEBRA-77\n");
        let found = scan(&r.dir, &Mode::Tree("HEAD".into()), &d).unwrap();
        let text = rendered(&found);
        assert_eq!(found.len(), 2, "{text}");
        assert!(text.contains("notes.txt:3"), "{text}");
        assert!(text.contains("denylist entry 2"), "{text}");
        let lower = text.to_lowercase();
        assert!(!lower.contains("quokka"), "{text}");
        assert!(!lower.contains("zebra"), "{text}");
        assert!(
            !lower.contains("line"),
            "the matching line is never shown: {text}"
        );
        assert!(!lower.contains("alpha"), "{text}");
    }

    #[test] // spec: QA-086
    fn binary_file_path_and_text_inside_are_scanned() {
        // Every blob is read as text too (R34), so an address inside a binary is found.
        let r = Repo::new();
        let base = r.commit("base");
        let mut content = b"\x00\x01".to_vec();
        content.extend_from_slice(format!("by {}", mail("jdoe", "uni.edu")).as_bytes());
        r.write("quokka-zebra-77.bin", &content);
        r.write("plain.bin", &content);
        r.commit("add binaries");
        let d = deny("quokka-zebra-77");
        for mode in [
            Mode::Tree("HEAD".into()),
            Mode::Range(format!("{base}..HEAD")),
        ] {
            let found = scan(&r.dir, &mode, &d).unwrap();
            let text = rendered(&found);
            assert_eq!(found.len(), 3, "{mode:?}: {text}");
            assert_eq!(
                found
                    .iter()
                    .filter(|f| f.place.contains("file name"))
                    .map(|f| &f.what)
                    .collect::<Vec<_>>(),
                [&What::Denylist(1)],
                "{text}"
            );
            assert_eq!(
                found
                    .iter()
                    .filter(|f| matches!(f.what, What::Email(_)))
                    .count(),
                2,
                "{text}"
            );
            assert!(!text.contains("jdoe") && !text.contains("quokka"), "{text}");
        }
    }

    // ---- --range -----------------------------------------------------------------------------

    #[test] // spec: QA-086
    fn range_mode_scans_added_lines_paths_messages_and_identities() {
        let r = Repo::new();
        let u = u();
        // Already on the base: not this range's business.
        r.write("old.txt", mail("old", "gmail.com").as_bytes());
        let base = r.commit("base");
        r.write(
            "new.txt",
            format!("ok\n{}\n", mail("jdoe", "uni.edu")).as_bytes(),
        );
        r.commit_as(
            &mail("dev", "gmail.com"),
            "noreply@github.com",
            &format!("add new\n\nbuilt in C:\\{u}\\jdoe\\src\n"),
        );
        let found = scan(&r.dir, &Mode::Range(format!("{base}..HEAD")), &none()).unwrap();
        let text = rendered(&found);
        assert_eq!(found.len(), 3, "{text}");
        assert!(
            found.iter().any(|f| f.place.starts_with("new.txt:2")),
            "{text}"
        );
        assert!(
            found.iter().any(|f| matches!(f.what, What::AuthorEmail(_))),
            "{text}"
        );
        assert!(
            found.iter().any(|f| f.place.contains("message line 3")),
            "{text}"
        );
        assert!(!text.contains("old.txt"), "{text}");
        assert!(!text.contains("jdoe") && !text.contains("dev@"), "{text}");
    }

    #[test] // spec: QA-086
    fn range_mode_sees_lines_added_then_removed() {
        let r = Repo::new();
        let base = r.commit("base");
        r.write("a.txt", format!("{}\n", mail("x", "gmail.com")).as_bytes());
        r.commit("add");
        r.write("a.txt", b"clean\n");
        r.commit("remove");
        let found = scan(&r.dir, &Mode::Range(format!("{base}..HEAD")), &none()).unwrap();
        assert_eq!(found.len(), 1, "{}", rendered(&found));
    }

    #[test] // spec: QA-086
    fn range_mode_scans_renamed_paths() {
        let r = Repo::new();
        r.write("a.txt", b"same\n");
        let base = r.commit("base");
        r.git(&["mv", "a.txt", "quokka-zebra-77.txt"]);
        r.commit("rename");
        let found = scan(
            &r.dir,
            &Mode::Range(format!("{base}..HEAD")),
            &deny("quokka-zebra-77"),
        )
        .unwrap();
        assert_eq!(found.len(), 1, "{}", rendered(&found));
        assert!(!found[0].place.contains("quokka"), "{}", found[0]);
    }

    #[test] // spec: QA-086
    fn bad_revisions_are_errors_not_passes() {
        let r = Repo::new();
        r.commit("base");
        for mode in [
            Mode::Range("nope..HEAD".into()),
            Mode::Range("HEAD...HEAD".into()),
            Mode::Range("-x..HEAD".into()),
            Mode::Range("HEAD..".into()),
            Mode::Tree("nope".into()),
            Mode::Commits("nope".into()),
        ] {
            assert!(scan(&r.dir, &mode, &none()).is_err(), "{mode:?}");
        }
    }

    // ---- identities --------------------------------------------------------------------------

    #[test] // spec: QA-086
    fn identity_check_flags_a_bad_author_and_trailer() {
        let r = Repo::new();
        let base = r.commit("base");
        r.write(
            "x.txt",
            format!("{}\n", mail("content", "gmail.com")).as_bytes(),
        );
        r.commit_as(
            &mail("dev", "gmail.com"),
            "noreply@github.com",
            &format!(
                "work\n\nCo-Authored-By: Claude <noreply@anthropic.com>\nSigned-off-by: Me <{OK_EMAIL}>\nCo-authored-by: Pal <{}>\n",
                mail("pal", "uni.edu")
            ),
        );
        r.commit_as(OK_EMAIL, &mail("ci", "corp.com"), "second");
        let found = scan(&r.dir, &Mode::Commits(format!("{base}..HEAD")), &none()).unwrap();
        let text = rendered(&found);
        let kinds: Vec<&What> = found.iter().map(|f| &f.what).collect();
        assert_eq!(kinds.len(), 3, "{text}");
        assert!(
            kinds.iter().any(|w| matches!(w, What::AuthorEmail(_))),
            "{text}"
        );
        assert!(
            kinds.iter().any(|w| matches!(w, What::CommitterEmail(_))),
            "{text}"
        );
        assert!(
            kinds.iter().any(|w| matches!(w, What::TrailerEmail(_))),
            "{text}"
        );
        // --commits never looks at content.
        assert!(!text.contains("x.txt"), "{text}");
    }

    #[test] // spec: QA-086
    fn identity_check_passes_no_reply_identities_and_checks_names_against_the_denylist() {
        let r = Repo::new();
        r.commit_as(OK_EMAIL, "noreply@github.com", "one");
        let found = scan(&r.dir, &Mode::Commits("HEAD".into()), &none()).unwrap();
        assert!(found.is_empty(), "{}", rendered(&found));
        // The fixture's author name is "Someone".
        let found = scan(&r.dir, &Mode::Commits("HEAD".into()), &deny("someone")).unwrap();
        assert_eq!(found.len(), 1, "{}", rendered(&found));
        assert!(!rendered(&found).to_lowercase().contains("someone"));
    }

    // ---- pre-push ----------------------------------------------------------------------------

    #[test] // spec: QA-086
    fn new_branch_push_scans_only_commits_the_remote_lacks() {
        let r = Repo::new();
        // What the remote has (an excluded id) is already public and not rescanned.
        r.write("old.txt", b"quokka-zebra-77\n");
        let public = r.commit("public");
        r.git(&["checkout", "-q", "-b", "feature"]);
        r.write("new.txt", b"clean\n");
        let clean_head = r.commit("clean");
        let d = deny("quokka-zebra-77");
        let push = |head: &str, exclude: Vec<String>| PushScan::NewBranch {
            remote_ref: "refs/heads/feature".into(),
            head: head.into(),
            exclude,
        };
        let found = scan_push(&r.dir, &push(&clean_head, vec![public.clone()]), &d).unwrap();
        assert!(found.is_empty(), "{}", rendered(&found));
        // A new commit with a hit is found, and so is its message.
        r.write("new.txt", b"QUOKKA-ZEBRA-77\n");
        let dirty_head = r.commit("quokka-zebra-77 in the message");
        let found = scan_push(&r.dir, &push(&dirty_head, vec![public.clone()]), &d).unwrap();
        assert_eq!(found.len(), 2, "{}", rendered(&found));
        // When the remote has nothing, everything reachable is new.
        let found = scan_push(&r.dir, &push(&dirty_head, vec![]), &d).unwrap();
        assert_eq!(found.len(), 3, "{}", rendered(&found));
        // An exclusion that isn't an object id is an error, not a pass.
        assert!(scan_push(&r.dir, &push(&dirty_head, vec!["--all".into()]), &d).is_err());
    }

    #[test] // spec: QA-086
    fn existing_branch_push_scans_remote_to_local() {
        let r = Repo::new();
        let base = r.commit("base");
        r.write("a.txt", b"quokka-zebra-77\n");
        let head = r.commit("add");
        let push = PushScan::Range {
            remote_ref: "refs/heads/main".into(),
            base,
            head,
            tips: vec![],
        };
        let found = scan_push(&r.dir, &push, &deny("quokka-zebra-77")).unwrap();
        assert_eq!(found.len(), 1, "{}", rendered(&found));
        assert!(has_commit(&r.dir, &r.git(&["rev-parse", "HEAD"])));
        assert!(!has_commit(&r.dir, &"1".repeat(40)));
    }

    // ---- fix round 1 (ruling R33) ------------------------------------------------------------

    #[test] // spec: QA-086
    fn deleted_files_add_nothing_and_do_not_stop_the_scan() {
        let r = Repo::new();
        r.write(
            "gone.txt",
            format!("{}\n", mail("old", "gmail.com")).as_bytes(),
        );
        r.write("also-gone.txt", b"one\ntwo\n");
        let base = r.commit("base");
        std::fs::remove_file(r.dir.join("gone.txt")).unwrap();
        std::fs::remove_file(r.dir.join("also-gone.txt")).unwrap();
        r.write("kept.txt", b"clean\n");
        r.commit("delete two files");
        let found = scan(&r.dir, &Mode::Range(format!("{base}..HEAD")), &none()).unwrap();
        assert!(found.is_empty(), "{}", rendered(&found));
        // A deletion before an addition in the same commit doesn't hide the addition.
        std::fs::remove_file(r.dir.join("kept.txt")).unwrap();
        r.write(
            "z-new.txt",
            format!("{}\n", mail("x", "gmail.com")).as_bytes(),
        );
        r.commit("delete and add");
        let found = scan(&r.dir, &Mode::Range(format!("{base}..HEAD")), &none()).unwrap();
        assert_eq!(found.len(), 1, "{}", rendered(&found));
        assert!(found[0].place.starts_with("z-new.txt:1"), "{}", found[0]);
    }

    fn utf16le(text: &str, bom: bool) -> Vec<u8> {
        let mut out = if bom { vec![0xFF, 0xFE] } else { vec![] };
        out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        out
    }

    #[test] // spec: QA-086
    fn utf16_text_is_decoded_and_scanned() {
        let r = Repo::new();
        let base = r.commit("base");
        let u = u();
        let text = format!("first\nC:\\{u}\\jdoe\\x\n");
        r.write("bom.txt", &utf16le(&text, true));
        r.write("nobom.txt", &utf16le(&text, false));
        let mut be = vec![0xFE, 0xFF];
        be.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
        r.write("be.txt", &be);
        r.commit("utf-16");
        for mode in [
            Mode::Tree("HEAD".into()),
            Mode::Range(format!("{base}..HEAD")),
        ] {
            let found = scan(&r.dir, &mode, &none()).unwrap();
            let text = rendered(&found);
            assert_eq!(found.len(), 3, "{mode:?}: {text}");
            for f in &found {
                assert!(matches!(f.what, What::ProfilePath(_)), "{f}");
                assert!(f.place.contains(":2 (UTF-16"), "{f}");
            }
            assert!(!text.contains("jdoe"), "{text}");
        }
    }

    #[test] // spec: QA-086
    fn binary_blobs_are_searched_for_denylist_entries_and_profile_paths() {
        let r = Repo::new();
        let base = r.commit("base");
        let u = u();
        // A .json with a NUL byte, holding a denylist entry (in another case).
        r.write(
            "data.json",
            b"{\"a\": \"x\x00y\", \"who\": \"Quokka-Zebra-77\"}\n",
        );
        // A binary with an embedded UTF-16LE profile path.
        let mut bin = vec![0x89, 0x50, 0x00, 0x01, 0x02, 0x03];
        bin.extend(utf16le(&format!("C:\\{u}\\jdoe\\AppData"), false));
        bin.extend([0x00, 0x00, 0xFF, 0x10, 0x00, 0x7F]);
        r.write("tool.dat", &bin);
        // A binary with an ASCII placeholder path and no entry: nothing.
        let mut ok = vec![0x00, 0x01];
        ok.extend(format!("C:\\{u}\\runneradmin\\x").as_bytes());
        r.write("ok.dat", &ok);
        // The denylist entry in UTF-16LE inside a binary.
        let mut wide = vec![0x00, 0x05, 0x06];
        wide.extend(utf16le("QUOKKA-ZEBRA-77", false));
        wide.extend([0x00, 0x00, 0x09]);
        r.write("wide.dat", &wide);
        r.commit("binaries");
        let d = deny("quokka-zebra-77");
        for mode in [
            Mode::Tree("HEAD".into()),
            Mode::Range(format!("{base}..HEAD")),
        ] {
            let found = scan(&r.dir, &mode, &d).unwrap();
            let text = rendered(&found);
            assert_eq!(found.len(), 3, "{mode:?}: {text}");
            let at = |p: &str| found.iter().find(|f| f.place.starts_with(p)).unwrap();
            // Found by the text reading and the UTF-16 readings; the byte search adds nothing
            // they already found (R34 deduplication).
            assert_eq!(at("data.json:1").what, What::Denylist(1), "{text}");
            assert!(
                matches!(at("tool.dat:1 (UTF-16LE").what, What::ProfilePath(_)),
                "{text}"
            );
            assert_eq!(at("wide.dat:1 (UTF-16LE").what, What::Denylist(1), "{text}");
            let lower = text.to_lowercase();
            assert!(
                !lower.contains("quokka") && !lower.contains("jdoe"),
                "{text}"
            );
        }
    }

    #[test] // spec: QA-086
    fn new_branch_excludes_only_what_the_remote_has_not_stale_tracking_refs() {
        let r = Repo::new();
        let bare = r._tmp.path().join("remote.git");
        r.git(&["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
        r.git(&["remote", "add", "origin", bare.to_str().unwrap()]);
        // main is on the remote; it holds an entry, but it is already public.
        r.write("public.txt", b"quokka-zebra-77 public\n");
        let public = r.commit("public");
        r.git(&["push", "-q", "origin", "main"]);
        // `old` was pushed and then deleted on the remote: its tracking ref is stale.
        r.git(&["checkout", "-q", "-b", "old"]);
        r.write("secret.txt", b"quokka-zebra-77 never published\n");
        r.commit("on the deleted branch");
        r.git(&["push", "-q", "origin", "old"]);
        let out = Command::new("git")
            .arg("-C")
            .arg(&bare)
            .args(["update-ref", "-d", "refs/heads/old"])
            .output()
            .unwrap();
        assert!(out.status.success());
        assert!(!r.git(&["rev-parse", "refs/remotes/origin/old"]).is_empty());
        r.git(&["checkout", "-q", "-b", "feature"]);
        r.write("feature.txt", b"clean\n");
        let head = r.commit("feature");

        let tips = remote_tips(&r.dir, "origin").unwrap();
        assert_eq!(tips, vec![public.clone()]);
        let push = PushScan::NewBranch {
            remote_ref: "refs/heads/feature".into(),
            head,
            exclude: tips,
        };
        let found = scan_push(&r.dir, &push, &deny("quokka-zebra-77")).unwrap();
        // The stale branch's commit is scanned; main's isn't.
        assert_eq!(found.len(), 1, "{}", rendered(&found));
        assert!(found[0].place.starts_with("secret.txt:1"), "{}", found[0]);
        // A remote that can't be asked is an error (the hook refuses).
        assert!(remote_tips(&r.dir, "no-such-remote").is_err());
        assert!(remote_tips(&r.dir, "--upload-pack=x").is_err());
    }

    #[test] // spec: QA-086
    fn pushed_ref_names_and_annotated_tags_are_scanned() {
        let r = Repo::new();
        r.write("a.txt", b"clean\n");
        let commit = r.commit("clean");
        let d = deny("quokka-zebra-77");
        // The ref name.
        let push = PushScan::Range {
            remote_ref: "refs/heads/quokka-zebra-77/topic".into(),
            base: commit.clone(),
            head: commit.clone(),
            tips: vec![],
        };
        let found = scan_push(&r.dir, &push, &d).unwrap();
        assert_eq!(found.len(), 1, "{}", rendered(&found));
        assert_eq!(found[0].place, "pushed ref name refs/heads/***/topic");
        // An annotated tag: tagger e-mail, message and name.
        let out = r
            .cmd(&[
                "tag",
                "-a",
                "rel-quokka-zebra-77",
                "-m",
                &format!("release\n\nbuilt by {}\n", mail("jdoe", "uni.edu")),
            ])
            .env("GIT_COMMITTER_NAME", "Tagger")
            .env("GIT_COMMITTER_EMAIL", mail("tagger", "gmail.com"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let tag = r.git(&["rev-parse", "refs/tags/rel-quokka-zebra-77"]);
        assert_ne!(tag, commit);
        let push = PushScan::NewBranch {
            remote_ref: "refs/tags/v1".into(),
            head: tag,
            exclude: vec![commit],
        };
        let found = scan_push(&r.dir, &push, &d).unwrap();
        let text = rendered(&found);
        assert_eq!(found.len(), 3, "{text}");
        assert!(
            found.iter().any(|f| matches!(f.what, What::TaggerEmail(_))),
            "{text}"
        );
        assert!(
            found.iter().any(|f| f.place.contains("message line 3")),
            "{text}"
        );
        assert!(
            found.iter().any(|f| f.place.ends_with(" tag header")),
            "{text}"
        );
        let lower = text.to_lowercase();
        assert!(!lower.contains("quokka") && !lower.contains("gmail") && !lower.contains("uni"));
    }

    #[test] // spec: QA-086
    fn masks_never_echo_the_domain_or_a_denylist_entry() {
        let d = deny("quokkazebra");
        let addr = mail("jdoe", "mail.quokkazebra");
        let found = scan_line(&format!("contact {addr}"), &d);
        let shown: Vec<String> = found
            .iter()
            .map(|w| {
                Finding {
                    place: "f:1".into(),
                    what: w.clone(),
                }
                .to_string()
            })
            .collect();
        assert!(
            found.iter().any(|w| matches!(w, What::Email(_))),
            "{shown:?}"
        );
        for line in &shown {
            assert!(!line.contains("quokkazebra"), "{line}");
            assert!(!line.contains("mail."), "{line}");
        }
        assert!(shown.iter().any(|l| l.contains("j***@***")), "{shown:?}");
        // Commit identities: author and committer e-mails in the TLD.
        let r = Repo::new();
        r.commit_as(&addr, &mail("ci", "corp.quokkazebra"), "one");
        let found = scan(&r.dir, &Mode::Commits("HEAD".into()), &d).unwrap();
        let text = rendered(&found);
        assert!(
            found.iter().any(|f| matches!(f.what, What::AuthorEmail(_))),
            "{text}"
        );
        assert!(
            !text.contains("quokkazebra") && !text.contains("corp"),
            "{text}"
        );
    }

    #[test] // spec: QA-086
    fn encoded_spoofed_and_unc_forms_are_caught() {
        let u = u();
        for line in [
            format!("C:%5C{u}%5Czed"),
            format!("C:%5c{u}%5czed"),
            format!("C%3A%2F{u}%2Fzed"),
            format!("file:///c/{u}/zed"),
            format!(r"\\localhost\c$\{u}\zed"),
        ] {
            assert_eq!(paths_in(&line), 1, "{line}");
        }
        for line in [
            format!("https://{}@x", mail("jane", "gmail.com")),
            format!("jane%40{}", "gmail.com"),
            format!("https://jane%40gmail.com{}github.com/", '@'),
            mail("jan\u{e9}", "gmail.com"),
            mail("\u{e9}lise", "gmail.com"),
        ] {
            assert!(emails_in(&line) >= 1, "{line}");
        }
        // High-DPI asset names are file names, not addresses.
        for line in ["icon@2x.png", "icon@3X.png", "logo@10x.svg"] {
            assert_eq!(emails_in(line), 0, "{line}");
        }
    }

    #[test] // spec: QA-086
    fn format_characters_do_not_hide_a_denylist_entry() {
        let d = deny("quokka-zebra-77");
        for line in [
            "quokka\u{200B}-zebra-77",
            "quo\u{00AD}kka-zebra\u{2060}-77",
            "\u{FEFF}QUOKKA-\u{200D}ZEBRA-77",
        ] {
            assert_eq!(scan_line(line, &d), vec![What::Denylist(1)], "{line:?}");
            assert!(
                !redact(line, &d).to_lowercase().contains("zebra"),
                "{line:?}"
            );
        }
    }

    #[test] // spec: QA-086
    fn evil_merge_content_is_scanned() {
        let r = Repo::new();
        let base = r.commit("base");
        r.git(&["checkout", "-q", "-b", "side"]);
        r.write("side.txt", b"side\n");
        r.commit("side");
        r.git(&["checkout", "-q", "main"]);
        r.write("main.txt", b"main\n");
        r.commit("main");
        r.git(&["merge", "-q", "--no-ff", "--no-commit", "side"]);
        // Content that neither parent has, added in the merge commit itself.
        r.write(
            "evil.txt",
            format!("{}\n", mail("x", "gmail.com")).as_bytes(),
        );
        let merge = r.commit("merge side");
        let found = scan(&r.dir, &Mode::Range(format!("{base}..HEAD")), &none()).unwrap();
        assert_eq!(found.len(), 1, "{}", rendered(&found));
        assert!(found[0].place.contains(short(&merge)), "{}", found[0]);
    }

    /// Adds an index entry with `mode` pointing at `sha`, plus whatever else is staged, and
    /// commits without `add -A` (which would undo the entry).
    fn commit_index_entry(r: &Repo, mode: &str, sha: &str, path: &str, message: &str) -> String {
        r.git(&[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("{mode},{sha},{path}"),
        ]);
        r.git(&["commit", "-q", "-m", message]);
        r.git(&["rev-parse", "HEAD"])
    }

    #[test] // spec: QA-086
    fn symlink_targets_are_scanned() {
        let r = Repo::new();
        let base = r.commit("base");
        let u = u();
        let target = r.dir.join("target.txt");
        std::fs::write(&target, format!("C:/{u}/jdoe/notes")).unwrap();
        let blob = r.git(&["hash-object", "-w", "target.txt"]);
        std::fs::remove_file(&target).unwrap();
        commit_index_entry(&r, "120000", &blob, "link", "add a symlink");
        for mode in [
            Mode::Tree("HEAD".into()),
            Mode::Range(format!("{base}..HEAD")),
        ] {
            let found = scan(&r.dir, &mode, &none()).unwrap();
            assert_eq!(found.len(), 1, "{mode:?}: {}", rendered(&found));
            assert!(found[0].place.starts_with("link:1"), "{}", found[0]);
        }
    }

    #[test] // spec: QA-086
    fn submodules_are_scanned_by_gitmodules_and_path() {
        let r = Repo::new();
        let base = r.commit("base");
        r.write(
            ".gitmodules",
            b"[submodule \"sub\"]\n\tpath = sub\n\turl = https://example.com/quokka-zebra-77.git\n",
        );
        r.git(&["add", ".gitmodules"]);
        commit_index_entry(&r, "160000", &base, "sub", "add a submodule");
        let d = deny("quokka-zebra-77");
        for mode in [
            Mode::Tree("HEAD".into()),
            Mode::Range(format!("{base}..HEAD")),
        ] {
            let found = scan(&r.dir, &mode, &d).unwrap();
            assert_eq!(found.len(), 1, "{mode:?}: {}", rendered(&found));
            assert!(found[0].place.starts_with(".gitmodules:3"), "{}", found[0]);
        }
    }

    // ---- fix round 2 (ruling R34) ------------------------------------------------------------

    /// Commits `files` on top of a base commit and returns the base, for tree and range scans.
    fn commit_files(r: &Repo, files: &[(&str, Vec<u8>)]) -> String {
        let base = r.commit("base");
        for (name, bytes) in files {
            r.write(name, bytes);
        }
        r.commit("vectors");
        base
    }

    fn both_modes(base: &str) -> [Mode; 2] {
        [
            Mode::Tree("HEAD".into()),
            Mode::Range(format!("{base}..HEAD")),
        ]
    }

    #[test] // spec: QA-086
    fn a_bom_or_a_utf16_head_does_not_hide_utf8_content() {
        let r = Repo::new();
        let u = u();
        let path = format!("C:\\{u}\\zed\\x\n");
        let mut bom_le = vec![0xFF, 0xFE];
        bom_le.extend(path.as_bytes());
        let mut bom_be = vec![0xFE, 0xFF];
        bom_be.extend(b"quokka-zebra-77\n");
        // 4000 bytes of UTF-16LE, then a plain UTF-8 line.
        let mut head = utf16le(&"a\n".repeat(1000), false);
        head.extend(path.as_bytes());
        let base = commit_files(
            &r,
            &[
                ("bom-le.txt", bom_le),
                ("bom-be.txt", bom_be),
                ("utf16-head.txt", head),
            ],
        );
        for mode in both_modes(&base) {
            let found = scan(&r.dir, &mode, &deny("quokka-zebra-77")).unwrap();
            let text = rendered(&found);
            let at = |p: &str| {
                found
                    .iter()
                    .find(|f| f.place.starts_with(p))
                    .unwrap_or_else(|| panic!("{mode:?}: no finding at {p}: {text}"))
            };
            assert!(matches!(at("bom-le.txt:1").what, What::ProfilePath(_)));
            assert_eq!(at("bom-be.txt:1").what, What::Denylist(1));
            assert!(matches!(at("utf16-head.txt:").what, What::ProfilePath(_)));
            assert_eq!(found.len(), 3, "{mode:?}: {text}");
        }
    }

    #[test] // spec: QA-086
    fn late_and_mixed_utf16_content_is_found() {
        let r = Repo::new();
        let u = u();
        // 10 KB of ASCII, then UTF-16LE at an odd offset: a path, and an entry.
        let mut late_path = b"a\n".repeat(5000);
        late_path.push(b'\n');
        late_path.extend(utf16le(&format!("C:\\{u}\\zed\\x\n"), false));
        let mut late_entry = b"a\n".repeat(5000);
        late_entry.push(b'\n');
        late_entry.extend(utf16le("QUOKKA-ZEBRA-77\n", false));
        // Mixed: a UTF-8 line, binary bytes, then a UTF-16BE entry.
        let mut mixed = format!("note C:/{u}/zed/x\n").into_bytes();
        mixed.extend([0x00, 0x01, 0x02, 0xFF, 0x00]);
        mixed.extend("quokka-zebra-77".encode_utf16().flat_map(u16::to_be_bytes));
        mixed.extend([0x00, 0x0A]);
        let base = commit_files(
            &r,
            &[
                ("late-path.txt", late_path),
                ("late-entry.txt", late_entry),
                ("mixed.bin", mixed),
            ],
        );
        for mode in both_modes(&base) {
            let found = scan(&r.dir, &mode, &deny("quokka-zebra-77")).unwrap();
            let text = rendered(&found);
            let of = |p: &str| -> Vec<&What> {
                found
                    .iter()
                    .filter(|f| f.place.starts_with(p))
                    .map(|f| &f.what)
                    .collect()
            };
            assert!(
                matches!(of("late-path.txt")[..], [What::ProfilePath(_)]),
                "{mode:?}: {text}"
            );
            assert_eq!(
                of("late-entry.txt"),
                [&What::Denylist(1)],
                "{mode:?}: {text}"
            );
            let mixed = of("mixed.bin");
            assert_eq!(mixed.len(), 2, "{mode:?}: {text}");
            assert!(mixed.iter().any(|w| matches!(w, What::ProfilePath(_))));
            assert!(mixed.contains(&&What::Denylist(1)), "{mode:?}: {text}");
            assert!(!text.to_lowercase().contains("quokka"), "{text}");
        }
    }

    #[test] // spec: QA-086
    fn ls_remote_asks_the_push_url_not_the_fetch_url() {
        let r = Repo::new();
        let fetch = r._tmp.path().join("fetch.git");
        let push = r._tmp.path().join("push.git");
        for bare in [&fetch, &push] {
            r.git(&["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
        }
        // The fetch repository has the leak; the push destination is empty.
        r.write("leak.txt", b"quokka-zebra-77\n");
        let leak = r.commit("leak");
        r.git(&["push", "-q", fetch.to_str().unwrap(), "main"]);
        r.git(&["remote", "add", "origin", fetch.to_str().unwrap()]);
        r.git(&[
            "remote",
            "set-url",
            "--push",
            "origin",
            push.to_str().unwrap(),
        ]);
        let push_url = r.git(&["remote", "get-url", "--push", "origin"]);
        assert_eq!(remote_tips(&r.dir, "origin").unwrap(), vec![leak.clone()]);
        let tips = remote_tips(&r.dir, &push_url).unwrap();
        assert!(tips.is_empty(), "{tips:?}");
        let scan = PushScan::NewBranch {
            remote_ref: "refs/heads/main".into(),
            head: leak,
            exclude: tips,
        };
        let found = scan_push(&r.dir, &scan, &deny("quokka-zebra-77")).unwrap();
        assert_eq!(found.len(), 1, "{}", rendered(&found));
        // The ext:: transport runs a command, so it is never asked.
        assert!(remote_tips(&r.dir, "ext::sh -c true").is_err());
        assert!(remote_tips(&r.dir, "EXT::x").is_err());
    }

    #[test] // spec: QA-086
    fn ref_names_get_the_email_rule() {
        let r = Repo::new();
        let commit = r.commit("clean");
        let push = PushScan::Range {
            remote_ref: format!("refs/heads/{}", mail("jane.doe", "gmail.com")),
            base: commit.clone(),
            head: commit,
            tips: vec![],
        };
        let found = scan_push(&r.dir, &push, &none()).unwrap();
        assert_eq!(found.len(), 1, "{}", rendered(&found));
        assert!(matches!(found[0].what, What::Email(_)));
        assert!(!found[0].to_string().contains("gmail"), "{}", found[0]);
    }

    #[test] // spec: QA-086
    fn extra_commit_headers_and_mergetags_are_scanned() {
        let r = Repo::new();
        let base = r.commit("base");
        let tree = r.git(&["rev-parse", "HEAD^{tree}"]);
        let u = u();
        let raw = format!(
            "tree {tree}\nparent {base}\nauthor A <{OK_EMAIL}> 1 +0000\ncommitter C <{OK_EMAIL}> 1 +0000\nencoding ISO-8859-1\nx-extra C:\\{u}\\zed\\x\nmergetag object {base}\n type commit\n tag v0\n tagger T <{}> 1 +0000\n \n tag message quokka-zebra-77\ngpgsig -----BEGIN PGP SIGNATURE-----\n C:/{u}/zed/inside-the-signature\n -----END PGP SIGNATURE-----\n\nmessage\n",
            mail("tagger", "gmail.com")
        );
        let raw_path = r._tmp.path().join("raw-commit");
        std::fs::write(&raw_path, raw).unwrap();
        let sha = r.git(&[
            "hash-object",
            "-t",
            "commit",
            "-w",
            "--literally",
            raw_path.to_str().unwrap(),
        ]);
        let d = deny("quokka-zebra-77");
        let found = scan(&r.dir, &Mode::Range(format!("{base}..{sha}")), &d).unwrap();
        let text = rendered(&found);
        assert!(!text.contains("x-extra"), "{text}");
        // R35: the gpgsig header is scanned too (nothing is skipped).
        assert_eq!(found.len(), 4, "{text}");
        assert!(
            found
                .iter()
                .any(|f| f.place.ends_with("gpgsig header")
                    && matches!(f.what, What::ProfilePath(_))),
            "{text}"
        );
        assert!(
            found
                .iter()
                // R37: an unknown key is named by its position, never by its text.
                .any(|f| f.place.ends_with(" header #6") && matches!(f.what, What::ProfilePath(_))),
            "{text}"
        );
        assert!(
            found
                .iter()
                .any(|f| f.place.contains("mergetag tagger")
                    && matches!(f.what, What::TaggerEmail(_))),
            "{text}"
        );
        assert!(
            found
                .iter()
                .any(|f| f.place.contains("mergetag message") && f.what == What::Denylist(1)),
            "{text}"
        );
        // --commits checks the embedded tagger's identity only.
        let found = scan(&r.dir, &Mode::Commits(format!("{base}..{sha}")), &d).unwrap();
        assert_eq!(found.len(), 1, "{}", rendered(&found));
        assert!(matches!(found[0].what, What::TaggerEmail(_)));
    }

    #[test] // spec: QA-086
    fn short_denylist_entries_warn_without_echoing() {
        let d = deny("abcd\nlonger-entry\nxy\n");
        let w = d.warnings();
        assert_eq!(
            w,
            [
                "privacy denylist entry 1 is shorter than 5 characters and may match random binary data or signature text",
                "privacy denylist entry 3 is shorter than 5 characters and may match random binary data or signature text",
            ]
        );
        // Short entries still apply.
        assert_eq!(scan_line("xx ABCD yy", &d), vec![What::Denylist(1)]);
        assert!(deny("fiveC").warnings().is_empty());
    }

    #[test] // spec: QA-086
    fn a_nul_ends_a_profile_name_so_placeholders_in_binaries_stay_allowed() {
        let u = u();
        let line = format!("\u{0}\u{1}C:\\{u}\\runneradmin\u{0}\u{2}tail");
        assert_eq!(paths_in(&line), 0, "{line:?}");
        let line = format!("\u{0}C:\\{u}\\zed\u{0}");
        assert_eq!(paths_in(&line), 1, "{line:?}");
    }

    // ---- fix round 3 (ruling R35) ------------------------------------------------------------

    /// Writes a raw commit object (`hash-object --literally`) and returns its id.
    fn raw_commit(r: &Repo, body: &str) -> String {
        let path = r._tmp.path().join("raw-object");
        std::fs::write(&path, body).unwrap();
        r.git(&[
            "hash-object",
            "-t",
            "commit",
            "-w",
            "--literally",
            path.to_str().unwrap(),
        ])
    }

    /// `tree` and identity headers for a raw commit on top of `parent`.
    fn raw_head(r: &Repo, parent: &str) -> String {
        let tree = r.git(&["rev-parse", &format!("{parent}^{{tree}}")]);
        format!(
            "tree {tree}\nparent {parent}\nauthor A <{OK_EMAIL}> 1 +0000\ncommitter C <{OK_EMAIL}> 1 +0000\n"
        )
    }

    /// `text` as a header value: continuation lines start with a space.
    fn continued(text: &str) -> String {
        text.trim_end_matches('\n').replace('\n', "\n ")
    }

    /// A fake signature start, then a path, a denylist entry and a trailer address.
    fn fake_signature_body() -> String {
        let u = u();
        format!(
            "-----BEGIN PGP SIGNATURE-----\nC:\\{u}\\zed\\x\nquokka-zebra-77\nCo-Authored-By: J <{}>\n",
            mail("jane", "gmail.com")
        )
    }

    #[test] // spec: QA-086
    fn a_fake_signature_block_hides_nothing_in_a_commit_message() {
        let r = Repo::new();
        let base = r.commit("base");
        let sha = raw_commit(
            &r,
            &format!(
                "{}\nsubject\n\n{}",
                raw_head(&r, &base),
                fake_signature_body()
            ),
        );
        let d = deny("quokka-zebra-77");
        let found = scan(&r.dir, &Mode::Range(format!("{base}..{sha}")), &d).unwrap();
        let text = rendered(&found);
        assert_eq!(found.len(), 3, "{text}");
        assert!(found.iter().any(|f| matches!(f.what, What::ProfilePath(_))));
        assert!(found.iter().any(|f| f.what == What::Denylist(1)));
        assert!(
            found
                .iter()
                .any(|f| matches!(f.what, What::TrailerEmail(_)))
        );
        // --commits still sees the trailer.
        let found = scan(&r.dir, &Mode::Commits(format!("{base}..{sha}")), &d).unwrap();
        assert_eq!(found.len(), 1, "{}", rendered(&found));
        assert!(matches!(found[0].what, What::TrailerEmail(_)));
    }

    #[test] // spec: QA-086
    fn a_fake_signature_block_hides_nothing_in_tag_and_mergetag_messages() {
        let r = Repo::new();
        let base = r.commit("base");
        let d = deny("quokka-zebra-77");
        // An annotated tag.
        r.git(&[
            "tag",
            "-a",
            "v1",
            "-m",
            &format!("release\n\n{}", fake_signature_body()),
        ]);
        let tag = r.git(&["rev-parse", "refs/tags/v1"]);
        let push = PushScan::NewBranch {
            remote_ref: "refs/tags/v1".into(),
            head: tag,
            exclude: vec![base.clone()],
        };
        let found = scan_push(&r.dir, &push, &d).unwrap();
        let text = rendered(&found);
        assert_eq!(found.len(), 3, "{text}");
        assert!(
            found.iter().all(|f| f.place.contains("message line")),
            "{text}"
        );
        // A mergetag.
        let tag_text = format!(
            "object {base}\ntype commit\ntag v0\ntagger T <{OK_EMAIL}> 1 +0000\n\nm\n{}",
            fake_signature_body()
        );
        let sha = raw_commit(
            &r,
            &format!(
                "{}mergetag {}\n\nmerge\n",
                raw_head(&r, &base),
                continued(&tag_text)
            ),
        );
        let found = scan(&r.dir, &Mode::Range(format!("{base}..{sha}")), &d).unwrap();
        let text = rendered(&found);
        assert_eq!(found.len(), 3, "{text}");
        assert!(
            found.iter().all(|f| f.place.contains("mergetag message")),
            "{text}"
        );
    }

    #[test] // spec: QA-086
    fn malformed_id_headers_and_signatures_are_scanned() {
        let r = Repo::new();
        let base = r.commit("base");
        let u = u();
        let path = format!("C:\\{u}\\zed\\x");
        let tag_text =
            format!("object {path}\ntype {path}\ntag v0\ntagger T <{OK_EMAIL}> 1 +0000\n\nm\n");
        let body = format!(
            "{}tree {path}\nparent {path}\ngpgsig -----BEGIN PGP SIGNATURE-----\n {path}\n -----END PGP SIGNATURE-----\nmergetag {}\n\nmessage\n",
            raw_head(&r, &base),
            continued(&tag_text)
        );
        let sha = raw_commit(&r, &body);
        let found = scan(&r.dir, &Mode::Range(format!("{base}..{sha}")), &none()).unwrap();
        let text = rendered(&found);
        for place in [
            " tree header",
            " parent header",
            " gpgsig header",
            " mergetag object header",
            " mergetag type header",
        ] {
            assert!(
                found
                    .iter()
                    .any(|f| f.place.ends_with(place) && matches!(f.what, What::ProfilePath(_))),
                "{place}: {text}"
            );
        }
        assert_eq!(found.len(), 5, "{text}");
        // Well-formed ids and types are not findings.
        let clean = raw_commit(&r, &format!("{}\nclean\n", raw_head(&r, &base)));
        let found = scan(&r.dir, &Mode::Range(format!("{base}..{clean}")), &none()).unwrap();
        assert!(found.is_empty(), "{}", rendered(&found));
    }

    #[test] // spec: QA-086
    fn whole_ident_lines_are_scanned() {
        let r = Repo::new();
        let base = r.commit("base");
        let u = u();
        let tree = r.git(&["rev-parse", "HEAD^{tree}"]);
        let cases = [
            // A name holding an address.
            format!(
                "author {} <{OK_EMAIL}> 1 +0000\ncommitter C <{OK_EMAIL}> 1 +0000\n",
                mail("jane.doe", "gmail.com")
            ),
            // A name holding a path.
            format!("author C:\\{u}\\zed <{OK_EMAIL}> 1 +0000\ncommitter C <{OK_EMAIL}> 1 +0000\n"),
            // Text after the `>`.
            format!(
                "author A <{OK_EMAIL}> C:\\{u}\\zed 1 +0000\ncommitter C <{OK_EMAIL}> 1 +0000\n"
            ),
            // A continuation line under the committer.
            format!(
                "author A <{OK_EMAIL}> 1 +0000\ncommitter C <{OK_EMAIL}> 1 +0000\n C:\\{u}\\zed\n"
            ),
        ];
        for ident in cases {
            let sha = raw_commit(&r, &format!("tree {tree}\nparent {base}\n{ident}\nm\n"));
            for mode in [
                Mode::Range(format!("{base}..{sha}")),
                Mode::Commits(format!("{base}..{sha}")),
            ] {
                let found = scan(&r.dir, &mode, &none()).unwrap();
                let text = rendered(&found);
                assert_eq!(found.len(), 1, "{mode:?} {ident:?}: {text}");
                assert!(found[0].place.ends_with(" line"), "{text}");
                assert!(!text.contains("zed") && !text.contains("gmail"), "{text}");
            }
        }
    }

    /// Deterministic noise (xorshift), so the fixture is the same on every run.
    fn noise(seed: u64, len: usize) -> Vec<u8> {
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 32) as u8
            })
            .collect()
    }

    #[test] // spec: QA-086
    fn random_bytes_are_not_addresses_but_a_real_one_in_a_binary_is() {
        let d = none();
        // 1 MB of noise from seed 20: the plain text rule sees an "address" in it ...
        let blob = noise(20, 1 << 20);
        let text = String::from_utf8_lossy(&blob);
        let naive: usize = text
            .split('\n')
            .map(|l| {
                scan_line(l, &d)
                    .iter()
                    .filter(|w| matches!(w, What::Email(_)))
                    .count()
            })
            .sum();
        assert!(naive > 0, "the fixture must fool the plain rule");
        // ... but a blob with a NUL only reports printable, delimited addresses (R35).
        assert!(blob.contains(&0));
        assert!(blob_findings(&blob, &d).is_empty());
        // A real address stored in the binary is still found, as UTF-8 and as UTF-16LE.
        let mut with = blob.clone();
        with.extend(b"\x00");
        with.extend(mail("jane.doe", "gmail.com").as_bytes());
        // Three NULs keep the UTF-16 text on an even offset, after a U+0000 unit.
        with.extend(b"\x00\x00\x00");
        with.extend(utf16le(&mail("rob.roe", "example-mail.org"), false));
        with.extend(b"\x00\x00");
        let hits = blob_findings(&with, &d);
        assert_eq!(
            hits.iter()
                .filter(|h| matches!(h.what, What::Email(_)))
                .count(),
            2,
            "{hits:?}"
        );
        // Text without a NUL keeps the plain rule: non-ASCII local parts count there.
        let plain = format!("{}\n", mail("jan\u{e9}", "gmail.com"));
        assert_eq!(blob_findings(plain.as_bytes(), &d).len(), 1);
    }

    #[test] // spec: QA-086
    fn a_bom_brings_the_utf16_readings_without_a_nul() {
        // UTF-16 text whose code units have no zero byte (CJK, Cyrillic): only the BOM tells.
        let d = deny(
            "\u{6e2c}\u{8a66}\u{8cc7}\u{6599}\n\u{0422}\u{0435}\u{0441}\u{0442}\u{043e}\u{0432}\u{044b}\u{0439}",
        );
        let cjk = "\u{6e2c}\u{8a66}\u{8cc7}\u{6599}";
        let cyr = "\u{0422}\u{0435}\u{0441}\u{0442}\u{043e}\u{0432}\u{044b}\u{0439}";
        let le = |t: &str| -> Vec<u8> {
            let mut b = vec![0xFF, 0xFE];
            b.extend(t.encode_utf16().flat_map(u16::to_le_bytes));
            b
        };
        let be = |t: &str| -> Vec<u8> {
            let mut b = vec![0xFE, 0xFF];
            b.extend(t.encode_utf16().flat_map(u16::to_be_bytes));
            b
        };
        for (bytes, entry) in [(le(cjk), 1), (be(cjk), 1), (le(cyr), 2), (be(cyr), 2)] {
            assert!(!bytes.contains(&0), "the vector has no NUL");
            let hits = blob_findings(&bytes, &d);
            assert!(
                hits.iter().any(|h| h.what == What::Denylist(entry)),
                "{hits:?}"
            );
        }
    }

    #[test] // spec: QA-086
    fn a_utf16_commit_message_is_read_as_utf16() {
        let r = Repo::new();
        let base = r.commit("base");
        let u = u();
        let mut body = raw_head(&r, &base).into_bytes();
        body.extend(b"encoding UTF-16LE\n\n");
        body.extend(utf16le(
            &format!(
                "subject\n\nC:\\{u}\\zed\\x\nCo-Authored-By: J <{}>\nquokka-zebra-77\n",
                mail("jane", "gmail.com")
            ),
            false,
        ));
        let path = r._tmp.path().join("raw-utf16");
        std::fs::write(&path, &body).unwrap();
        let sha = r.git(&[
            "hash-object",
            "-t",
            "commit",
            "-w",
            "--literally",
            path.to_str().unwrap(),
        ]);
        let d = deny("quokka-zebra-77");
        let found = scan(&r.dir, &Mode::Range(format!("{base}..{sha}")), &d).unwrap();
        let text = rendered(&found);
        assert_eq!(found.len(), 3, "{text}");
        assert!(found.iter().all(|f| f.place.contains("(UTF-16")), "{text}");
        let found = scan(&r.dir, &Mode::Commits(format!("{base}..{sha}")), &d).unwrap();
        assert_eq!(found.len(), 1, "{}", rendered(&found));
        assert!(matches!(found[0].what, What::TrailerEmail(_)));
    }

    #[test] // spec: QA-086
    fn wide_whitespace_before_an_address_or_path_does_not_panic() {
        // U+2028 is whitespace three bytes wide; offsets after it must stay on a boundary.
        let u = u();
        for line in [
            format!("\u{2028}{}", mail("jane", "gmail.com")),
            format!("x\u{3000}https://{}/", mail("tok", "host.com")),
            format!("\u{2028}https://h/c/{u}/zed"),
        ] {
            let _ = scan_line(&line, &none());
        }
        assert_eq!(
            emails_in(&format!("\u{2028}{}", mail("jane", "gmail.com"))),
            1
        );
    }

    #[test] // spec: QA-086
    fn ref_name_findings_cover_the_cli_ref_name() {
        let d = deny("quokka-zebra-77");
        let found = ref_name_findings("refs/heads/quokka-zebra-77", &d);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].place, "pushed ref name refs/heads/***");
        assert!(ref_name_findings("refs/heads/feature/x", &d).is_empty());
    }

    // ---- fix round 4 (ruling R37) ------------------------------------------------------------

    /// A well-formed id for pure commit and tag texts (never looked up).
    const SOME_ID: &str = "0123456789abcdef0123456789abcdef01234567";

    /// The commit's headers up to the identities, then `extra` headers and a message.
    fn commit_text(extra: &str) -> String {
        format!(
            "tree {SOME_ID}\nparent {SOME_ID}\nauthor A <{OK_EMAIL}> 1 +0000\ncommitter C <{OK_EMAIL}> 1 +0000\n{extra}\nm\n"
        )
    }

    /// The findings in one raw commit text, with content (`--range`) or without (`--commits`).
    fn commit_text_findings(raw: &str, d: &Denylist, content: bool) -> Vec<Finding> {
        let mut out = Vec::new();
        commit_findings(SOME_ID, raw, d, content, &mut out);
        out
    }

    /// Texts that must never be printed by the header-key vectors.
    const NEVER_SHOWN: [&str; 7] = ["zed", "gmail", "jane", "quokka", "wombat", "x-foo", "x-a "];

    fn assert_never_shown(text: &str) {
        for secret in NEVER_SHOWN {
            assert!(!text.contains(secret), "`{secret}` printed: {text}");
        }
    }

    #[test] // spec: QA-086
    fn header_keys_are_scanned_and_never_printed() {
        let u = u();
        let path = format!("C:\\{u}\\zed\\x");
        let jane = mail("jane.private", "gmail.com");
        let d = deny("quokka-zebra-77\nwombat-heron-12");
        // (extra headers, findings): the key is scanned like the value (R37, I1).
        let cases: Vec<(String, usize)> = vec![
            (format!("x-foo\t{path}\n"), 1),
            (format!("{path}\n"), 1),
            (format!("{path} val\n"), 1),
            (format!("{jane} v\n"), 1),
            ("quokka-zebra-77 v\n".into(), 1),
            ("quokka-zebra-77\n".into(), 1),
            (format!("x-foo\u{0}{path}\n"), 1),
            // The key echo vectors: an address, a path and entries in the key itself.
            (format!("{jane} {path} wombat-heron-12\n"), 3),
            (format!("{path}.wombat-heron-12 v\n"), 2),
            ("x-quokka-zebra-77 wombat-heron-12\n".into(), 2),
            // A continuation line under an unknown key.
            (format!("x-a v\n {path}\n"), 1),
        ];
        for (extra, n) in &cases {
            let found = commit_text_findings(&commit_text(extra), &d, true);
            let text = rendered(&found);
            assert_eq!(found.len(), *n, "{extra:?}: {text}");
            assert!(
                found.iter().all(|f| f.place.ends_with(" header #5")),
                "{extra:?}: {text}"
            );
            assert_never_shown(&text);
        }
        // The same keys inside a mergetag, and in an annotated tag.
        for (extra, n) in &cases {
            let tag_text = format!(
                "object {SOME_ID}\ntype commit\ntag v0\n{extra}tagger T <{OK_EMAIL}> 1 +0000\n\nm\n"
            );
            let raw = commit_text(&format!("mergetag {}\n", continued(&tag_text)));
            let found = commit_text_findings(&raw, &d, true);
            let text = rendered(&found);
            assert_eq!(found.len(), *n, "mergetag {extra:?}: {text}");
            assert!(
                found
                    .iter()
                    .all(|f| f.place.ends_with(" mergetag header #4")),
                "{text}"
            );
            assert_never_shown(&text);
            let mut found = Vec::new();
            tag_text_findings(&tag_text, "tag abc1234", &d, true, &mut found);
            let text = rendered(&found);
            assert_eq!(found.len(), *n, "tag {extra:?}: {text}");
            assert!(
                found.iter().all(|f| f.place == "tag abc1234 header #4"),
                "{text}"
            );
            assert_never_shown(&text);
        }
        // A continuation line before any header is scanned as a header of its own.
        let raw = format!(" {path}\n{}", commit_text(""));
        let found = commit_text_findings(&raw, &d, true);
        assert_eq!(found.len(), 1, "{}", rendered(&found));
        assert_eq!(
            found[0].place,
            format!("commit {} header #1", short(SOME_ID))
        );
        // Standard keys are named; nothing else ever is.
        assert_eq!(header_label("gpgsig-sha256", 7), "gpgsig-sha256 header");
        assert_eq!(header_label("x-foo", 7), "header #7");
        assert_eq!(header_label("Tree", 1), "header #1");
        // Only lowercase, full-length ids are skipped unscanned.
        assert!(is_object_id(SOME_ID));
        assert!(!is_object_id(&SOME_ID.to_ascii_uppercase()));
        assert!(!is_object_id(&format!("{SOME_ID} x")));
    }

    #[test] // spec: QA-086
    fn header_keys_are_scanned_end_to_end_without_echo() {
        let r = Repo::new();
        let base = r.commit("base");
        let u = u();
        let jane = mail("jane.private", "gmail.com");
        let sha = raw_commit(
            &r,
            &format!(
                "{}{jane} C:\\{u}\\zed\\x quokka-zebra-77\n\nm\n",
                raw_head(&r, &base)
            ),
        );
        let d = deny("quokka-zebra-77");
        let found = scan(&r.dir, &Mode::Range(format!("{base}..{sha}")), &d).unwrap();
        let text = rendered(&found);
        assert_eq!(found.len(), 3, "{text}");
        assert!(text.contains(" header #5: "), "{text}");
        assert_never_shown(&text);
    }

    #[test] // spec: QA-086
    fn a_path_inside_an_ident_address_is_found() {
        let u = u();
        let addr = mail(&format!("C:\\{u}\\zed\\x"), "users.noreply.github.com");
        let d = none();
        let raw_author = format!(
            "tree {SOME_ID}\nauthor A <{addr}> 1 +0000\ncommitter C <{OK_EMAIL}> 1 +0000\n\nm\n"
        );
        let raw_committer = format!(
            "tree {SOME_ID}\nauthor A <{OK_EMAIL}> 1 +0000\ncommitter C <{addr}> 1 +0000\n\nm\n"
        );
        let tag_text =
            format!("object {SOME_ID}\ntype commit\ntag v0\ntagger T <{addr}> 1 +0000\n\nm\n");
        let raw_mergetag = commit_text(&format!("mergetag {}\n", continued(&tag_text)));
        for (raw, place) in [
            (&raw_author, " author e-mail"),
            (&raw_committer, " committer e-mail"),
            (&raw_mergetag, " mergetag tagger e-mail"),
        ] {
            // Both --range and --commits: the address is identity data.
            for content in [true, false] {
                let found = commit_text_findings(raw, &d, content);
                let text = rendered(&found);
                assert_eq!(found.len(), 1, "{place}: {text}");
                assert!(found[0].place.ends_with(place), "{text}");
                assert!(matches!(found[0].what, What::ProfilePath(_)), "{text}");
                assert!(!text.contains("zed"), "{text}");
            }
        }
        // An annotated tag's tagger, with and without content.
        for content in [true, false] {
            let mut found = Vec::new();
            tag_text_findings(&tag_text, "tag abc1234", &d, content, &mut found);
            assert_eq!(found.len(), 1, "{}", rendered(&found));
            assert_eq!(found[0].place, "tag abc1234 tagger e-mail");
        }
    }

    #[test] // spec: QA-086
    fn a_bom_file_without_a_nul_is_decoded_in_range_mode_too() {
        let r = Repo::new();
        let cjk = "\u{6e2c}\u{8a66}\u{8cc7}\u{6599}";
        let d = deny(&format!("quokka-zebra-77\n{cjk}"));
        let mut le = vec![0xFF, 0xFE];
        le.extend(cjk.encode_utf16().flat_map(u16::to_le_bytes));
        let mut be = vec![0xFE, 0xFF];
        be.extend(cjk.encode_utf16().flat_map(u16::to_be_bytes));
        assert!(
            !le.contains(&0) && !be.contains(&0),
            "the vectors have no NUL"
        );
        // One test picks whole-blob reading for --tree and --range alike (R37, I2).
        assert!(read_whole(&le) && read_whole(&be));
        let base = commit_files(&r, &[("le.txt", le), ("be.txt", be)]);
        for mode in both_modes(&base) {
            let found = scan(&r.dir, &mode, &d).unwrap();
            let text = rendered(&found);
            for file in ["le.txt", "be.txt"] {
                assert!(
                    found
                        .iter()
                        .any(|f| f.place.starts_with(file) && f.what == What::Denylist(2)),
                    "{mode:?} {file}: {text}"
                );
            }
        }
    }

    #[test] // spec: QA-086
    fn binary_addresses_may_end_at_sentence_or_path_punctuation() {
        let d = none();
        let emails = |blob: &[u8]| {
            blob_findings(blob, &d)
                .iter()
                .filter(|h| matches!(h.what, What::Email(_)))
                .count()
        };
        let addr = mail("carl.marlowe", "protonmail.com");
        for tail in [".", ". See", "!", "?", "/", "-", "-x"] {
            let blob = [b"\x00\x01 ", addr.as_bytes(), tail.as_bytes(), b"\x00"].concat();
            assert_eq!(emails(&blob), 1, "{tail:?}");
        }
        // Still 8 characters or more, and still a delimiter before and after.
        let blob = [b"\x00 ", mail("a", "bc.co").as_bytes(), b".\x00"].concat();
        assert_eq!(emails(&blob), 0);
        let blob = [b"\x00 ", addr.as_bytes(), b"_\x00"].concat();
        assert_eq!(emails(&blob), 0);
        let blob = [b"\x00~", addr.as_bytes(), b".\x00"].concat();
        assert_eq!(emails(&blob), 0);
    }

    #[test] // spec: QA-086
    fn two_addresses_that_mask_alike_stay_two_findings() {
        let d = none();
        let one = mail("jane.one", "gmail.com");
        let two = mail("jane.two", "gmail.com");
        let line = format!("to {one} and {two}\n");
        let emails = |hits: &[BlobHit]| -> Vec<What> {
            hits.iter()
                .filter(|h| matches!(h.what, What::Email(_)))
                .map(|h| h.what.clone())
                .collect()
        };
        // Text: both, though they print alike (R37, M3).
        let found = emails(&blob_findings(line.as_bytes(), &d));
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[0], found[1]);
        // The same address twice on one line is one finding.
        let same = format!("{one} {one}\n");
        assert_eq!(emails(&blob_findings(same.as_bytes(), &d)).len(), 1);
        // The UTF-16 readings of a blob.
        assert_eq!(emails(&blob_findings(&utf16le(&line, false), &d)).len(), 2);
        // The UTF-16 readings of a commit message.
        let message = String::from_utf8(utf16le(&format!("subject\n\n{line}"), false)).unwrap();
        let mut out = Vec::new();
        message_findings(&message, "commit abc1234", &d, true, true, &mut out);
        assert_eq!(out.len(), 2, "{}", rendered(&out));
    }

    #[test] // spec: QA-086
    fn a_line_with_thousands_of_addresses_or_paths_scans_in_linear_time() {
        // Every per-match question about "the token before this match" is answered by one
        // forward walk of the line (R37, M5). The quadratic version took about a minute here
        // in a debug build, this one well under a second (see the fix-round-4 report); the
        // bound below is generous for slow, busy machines.
        let start = std::time::Instant::now();
        let line = format!("{};", mail("u1", "y.zz")).repeat(12_000);
        assert_eq!(emails_in(&line), 12_000);
        // In one URL token: the first is userinfo, every later one isn't.
        assert_eq!(emails_in(&format!("ssh://{line}")), 11_999);
        let u = u();
        let paths = format!("/c/{u}/a").repeat(12_000);
        assert_eq!(paths_in(&paths), 12_000);
        assert_eq!(paths_in(&format!("https://h{paths}")), 0);
        assert_eq!(paths_in(&format!("file://{paths}")), 12_000);
        let took = start.elapsed();
        assert!(took < std::time::Duration::from_secs(5), "{took:?}");
    }

    // ---- recorded fixtures (QA-067) ----------------------------------------------------------

    fn fixture_hits(line: &str, allow: &AllowList) -> Vec<String> {
        fixture_names(line, allow)
            .into_iter()
            .map(|w| match w {
                What::FixtureName(m) => m,
                other => panic!("not a fixture name: {other:?}"),
            })
            .collect()
    }

    fn test_allow_list() -> AllowList {
        AllowList::parse("# synthetic names\n\nFixture_Model.safetensors\nlil-test-nodes\n")
    }

    #[test] // spec: QA-067, QA-086
    fn unlisted_model_lora_and_node_names_in_a_fixture_are_findings() {
        let allow = test_allow_list();
        for (line, masked) in [
            (
                r#"{"ckpt_name": "dreamy_mix_v3.safetensors"}"#,
                "d***.safetensors",
            ),
            (
                r#"{"lora_name": "loras/Some_Style.SAFETENSORS"}"#,
                "s***.safetensors",
            ),
            (
                r#"{"unet": "C:\\comfy\\models\\flux-q8.gguf"}"#,
                "f***.gguf",
            ),
            (r#"["vae", "kl-f8.pt", 0]"#, "k***.pt"),
            (
                r#"{"name": "my_fixture_model.safetensors"}"#,
                "m***.safetensors",
            ),
            (
                r#"{"python_module": "custom_nodes.ComfyUI-Some-Pack"}"#,
                "custom_nodes.c***",
            ),
            (
                r#""path": "C:\\comfy\\custom_nodes\\other-pack\\nodes.py""#,
                "custom_nodes\\o***",
            ),
        ] {
            assert_eq!(fixture_hits(line, &allow), [masked], "{line}");
        }
        let both = r#"{"a": "one.ckpt", "b": "custom_nodes/two-pack/x.py"}"#;
        assert_eq!(fixture_hits(both, &allow).len(), 2, "{both}");
    }

    #[test] // spec: QA-067, QA-086
    fn listed_names_and_other_text_in_a_fixture_pass() {
        let allow = test_allow_list();
        for line in [
            r#"{"ckpt_name": "fixture_model.safetensors"}"#,
            r#"{"ckpt_name": "models/checkpoints/FIXTURE_MODEL.safetensors"}"#,
            r#""C:\\comfy\\models\\Fixture_Model.safetensors""#,
            r#"{"python_module": "custom_nodes.lil-test-nodes"}"#,
            "custom_nodes/lil-test-nodes/nodes.py",
            r#"{"filename": "<string>", "type": "<string>"}"#,
            "/usr/bin/env and weights.binary and a.safetensors_index",
            "the custom_nodes folder",
            r#""/.safetensors""#,
        ] {
            assert_eq!(fixture_hits(line, &allow), Vec::<String>::new(), "{line}");
        }
    }

    /// Whitespace ends a name too: a YAML-like `key: name` line is read as the name alone, so a
    /// listed one passes and an unlisted one is masked from its own first letter.
    #[test] // spec: QA-067, QA-086
    fn a_name_after_whitespace_is_read_alone() {
        let allow = test_allow_list();
        for line in [
            "ckpt_name: fixture_model.safetensors",
            "ckpt_name:\tFixture_Model.safetensors",
            "- fixture_model.safetensors",
        ] {
            assert_eq!(fixture_hits(line, &allow), Vec::<String>::new(), "{line}");
        }
        assert_eq!(
            fixture_hits("ckpt_name: dreamy_mix.safetensors", &allow),
            ["d***.safetensors"]
        );
        assert_eq!(
            fixture_hits("models: custom_nodes/other-pack and more", &allow),
            ["custom_nodes/o***"]
        );
    }

    #[test] // spec: QA-067, QA-086
    fn tree_and_range_scan_recorded_fixtures_against_their_allow_list() {
        let r = Repo::new();
        let base = r.commit("base");
        let fixture = format!("{RECORDED_FIXTURES}comfyui/9.9.9/history.json");
        let text = "{\n  \"ckpt_name\": \"dreamy_mix_v3.safetensors\",\n  \
                    \"vae\": \"fixture_model.safetensors\"\n}\n";
        r.write(&fixture, text.as_bytes());
        r.write(
            FIXTURE_ALLOW_LIST,
            b"# synthetic\nfixture_model.safetensors\n",
        );
        // The same text outside the recorded fixtures is not checked.
        r.write("docs/notes.json", text.as_bytes());
        r.commit("record");
        for (mode, place) in [
            (Mode::Tree("HEAD".into()), format!("{fixture}:2")),
            (
                Mode::Range(format!("{base}..HEAD")),
                format!("{fixture}:2 (commit "),
            ),
        ] {
            let found = scan(&r.dir, &mode, &none()).unwrap();
            assert_eq!(found.len(), 1, "{mode:?}: {}", rendered(&found));
            assert!(found[0].place.starts_with(&place), "{:?}", found[0]);
            assert_eq!(found[0].what, What::FixtureName("d***.safetensors".into()));
            assert!(!rendered(&found).contains("dreamy"), "the name is masked");
        }

        // Listed, it passes.
        r.write(
            FIXTURE_ALLOW_LIST,
            b"# synthetic\nfixture_model.safetensors\ndreamy_mix_v3.safetensors\n",
        );
        r.commit("list it");
        for mode in [
            Mode::Tree("HEAD".into()),
            Mode::Range(format!("{base}..HEAD")),
        ] {
            let found = scan(&r.dir, &mode, &none()).unwrap();
            assert!(found.is_empty(), "{mode:?}: {}", rendered(&found));
        }
    }

    /// The recorded fixtures in this repository name no model, LoRA or custom node that isn't
    /// on their allow-list.
    #[test] // spec: QA-067, QA-086
    fn the_committed_fixtures_pass() {
        let root = workspace_root();
        let allow = std::fs::read_to_string(root.join(FIXTURE_ALLOW_LIST))
            .map(|t| AllowList::parse(&t))
            .unwrap_or_default();
        let mut stack = vec![root.join(RECORDED_FIXTURES)];
        let mut files = 0;
        let mut found = Vec::new();
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                let rel = path
                    .strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                if !is_recorded_fixture(&rel) {
                    continue;
                }
                files += 1;
                for (line, what) in fixture_findings(&std::fs::read(&path).unwrap(), &allow) {
                    found.push(format!("{rel}:{line}: {what}"));
                }
            }
        }
        assert!(files > 0, "no recorded fixtures under {RECORDED_FIXTURES}");
        assert!(found.is_empty(), "{found:#?}");
    }

    // ---- private ids -------------------------------------------------------------------------
    // Every flagged id is assembled at run time ([`cat`]), so this file's own lines carry none.

    fn cat(parts: &[&str]) -> String {
        parts.concat()
    }

    // Every id below is invented: tests, comments and docs never name a real one. The public
    // names on the keep-list are public, so they are written as they are.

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
            &cat(&["T9", "-x alone"]),
            "T9-7 alone",
            // On the keep-list.
            "a T4-class GPU",
            "a T2-weighted scan",
            "T5-base, T5-large, T5-small and T5-xxl",
        ] {
            assert!(private_ids(kept).is_empty(), "{kept}");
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

    fn range(base: &str, head: &str) -> PushScan {
        range_to("feature", base, head, vec![])
    }

    fn range_to(branch: &str, base: &str, head: &str, tips: Vec<String>) -> PushScan {
        PushScan::Range {
            remote_ref: format!("refs/heads/{branch}"),
            base: base.into(),
            head: head.into(),
            tips,
        }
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

    #[test] // spec: QA-086
    fn the_tips_held_are_asked_of_git_at_once_with_has_commits_meaning() {
        let r = Repo::new();
        let commit = r.commit("Base");
        r.git(&["tag", "-a", "v1", "-m", "Release"]);
        let tag = r.git(&["rev-parse", "v1"]);
        r.write("a.txt", b"a\n");
        r.git(&["add", "a.txt"]);
        let blob = r.git(&["rev-parse", ":a.txt"]);
        let missing = "1".repeat(40);
        let asked = vec![
            commit.clone(),
            tag.clone(),
            blob,
            missing,
            "--all".to_string(),
        ];
        let held = held_commits(&r.dir, &asked);
        for sha in &asked {
            assert_eq!(held.contains(sha), has_commit(&r.dir, sha), "{sha}");
        }
        assert_eq!(held, HashSet::from([commit, tag]));
        // Git that can't run holds nothing: more is scanned, never less.
        assert!(held_commits(&r.dir.join("no-such-folder"), &asked).is_empty());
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

    // ---- git settings that would hide text ----------------------------------------------------

    #[test] // spec: QA-086
    fn an_inter_hunk_context_setting_hides_no_added_line() {
        let r = Repo::new();
        let lines: Vec<String> = (1..=10).map(|n| format!("line {n}")).collect();
        r.write("a.txt", format!("{}\n", lines.join("\n")).as_bytes());
        let base = r.commit("Base");
        let mut changed = lines.clone();
        changed[1] = "changed".into();
        changed[4] = format!(r"C:\{}\jdoe\AppData", u());
        r.write("a.txt", format!("{}\n", changed.join("\n")).as_bytes());
        let head = r.commit("Change");
        r.git(&["config", "diff.interHunkContext", "5"]);
        let found = scan_push(&r.dir, &range(&base, &head), &none()).unwrap();
        assert!(
            found.iter().any(|f| matches!(f.what, What::ProfilePath(_))),
            "{}",
            rendered(&found)
        );
        let found = scan(&r.dir, &Mode::Range(format!("{base}..{head}")), &none()).unwrap();
        assert!(
            found.iter().any(|f| matches!(f.what, What::ProfilePath(_))),
            "{}",
            rendered(&found)
        );
    }

    #[test] // spec: QA-086
    fn a_replacement_ref_hides_no_commit() {
        let r = Repo::new();
        let base = r.commit("Base");
        r.write("a.txt", format!(r"C:\{}\jdoe\AppData", u()).as_bytes());
        let real = r.commit("Real");
        r.git(&["checkout", "-q", &base]);
        r.write("a.txt", b"clean\n");
        let shown = r.commit("Shown");
        r.git(&["replace", &real, &shown]);
        let found = scan_push(&r.dir, &range(&base, &real), &none()).unwrap();
        assert!(
            found.iter().any(|f| matches!(f.what, What::ProfilePath(_))),
            "{}",
            rendered(&found)
        );
    }

    /// The spec and every plan doc hold no public id that the check takes for a private one.
    /// The only hits are main's old ids from earlier plans, counted per file (never written
    /// here); the later cleanup task removes them and empties this list.
    #[test] // plan DF: private ids
    fn the_spec_and_plan_docs_hold_no_public_id_the_check_flags() {
        let old: &[(&str, usize)] = &[
            ("2026-10-12-lilith-design.md", 5),
            ("2026-10-12-roadmap.md", 3),
            ("2026-10-16-plan-2b-core-platform-i-b.md", 6),
            ("2026-10-18-plan-3-core-platform-ii.md", 2),
            ("2026-10-21-plan-4a-shell-and-plumbing.md", 9),
            ("2026-11-04-plan-4b-core.md", 4),
            ("2026-12-04-plan-4c-panels.md", 1),
        ];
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
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                let kept = old
                    .iter()
                    .find(|(file, _)| *file == name)
                    .map_or(0, |(_, n)| *n);
                let text = std::fs::read_to_string(&path).unwrap();
                let mut ids: Vec<String> = Vec::new();
                for line in text.lines() {
                    for id in private_ids(line) {
                        if !ids.contains(&id) {
                            ids.push(id);
                        }
                    }
                }
                if ids.len() != kept {
                    found.push(format!(
                        "{}: {} ids, {kept} expected",
                        path.display(),
                        ids.len()
                    ));
                }
            }
        }
        assert!(docs > 10, "only {docs} docs read");
        assert!(found.is_empty(), "{found:#?}");
    }
}
