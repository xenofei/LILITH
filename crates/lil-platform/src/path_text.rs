//! Paths out of text: the user-profile folder in every spelling it is written in
//! ([`ProfileForm`], [`Profile`]), and the one rule that takes each path out of a line
//! ([`without_paths`]). The core's redaction (its rule 2), an engine's error lines
//! (QA-109) and an app's report messages (Appendix M "App reports", QA-118) all use it, so the
//! core and the apps cut the same way. It also holds the one list of file names a path's last
//! part may be kept as ([`kept_file_name`]), for every place that keeps a last part.
//!
//! The rule cuts when unsure: a line that holds a path separator (`\`, `/`, or
//! either percent-encoded, `%5C` and `%2F`) outside the kept part of a link loses everything
//! from the last clear break before the path to the end of the line. The clear breaks are few
//! and certain: the start and the end of a line and a tab; before a path with no root or with
//! only a lone `\` or `/` for one, `: ` and `"`; after a path that follows a
//! `"`, the next `"`; and, after a Windows-shaped path's root, a character no Windows name
//! holds. No quote, bracket or other character a name may hold is a break, and a harmless word
//! near a path goes with it. A Qt warning's location (`<location>:<line>[:<col>]: <message>`)
//! goes whole, by its shape. A kept link keeps only what can't hold a name, and of the text a
//! web address's cut drops, only an HTTP status and its reason, fixed words, come back
//! ([`without_paths`]).
//!
//! The rule has three known gaps, where a name holds a break (a name holds no tab or line
//! break, as no Windows name does); past them it leaves no word of a folder, file or user name
//! in a path it recognises as one. It is best effort: a name in free text outside a path is
//! not its to catch. The gaps:
//! - an alternate data stream's name that starts with a digit (`x.txt:2024 Sample`: a `:` that a
//!   digit follows ends a Windows-shaped path);
//! - a POSIX relative path's name that holds `: ` (`Sample: Name\x.png`: the words before the
//!   `: `);
//! - a POSIX name that holds `"`, which ends a path at its first match after a `"`
//!   (`"/home/x/Sample "SN" Name"`: the words after it) and starts one with no root after it
//!   (`Sample "SN" Name\x.png`: the words before it).

use std::path::Path;

use crate::fs::DriveKind;
use crate::paths::{is_drive_absolute, may_hand_on};

/// What the user-profile folder becomes.
pub const PROFILE: &str = "%USERPROFILE%";
/// A known literal this long or longer (in characters) goes wherever it is, inside a word too;
/// a shorter one only as a whole word.
pub const ANYWHERE_CHARS: usize = 6;

/// The user-profile folder, or another known folder: its drive letter (lower-cased) and its
/// parts, each in every spelling known for it (its long name and its 8.3 short name), the
/// longest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileForm {
    pub drive: Option<u8>,
    pub parts: Vec<Vec<String>>,
}

impl ProfileForm {
    /// `path` (`C:\Users\<user>`, `/` or `\` separators) as a form, each part in the one
    /// spelling it has there; `None` with no part.
    pub fn parse(path: &str) -> Option<ProfileForm> {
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
        let parts: Vec<Vec<String>> = segments.map(|s| vec![s.to_string()]).collect();
        (!parts.is_empty()).then_some(ProfileForm { drive, parts })
    }

    /// The spellings `paths` of one folder as forms. Those with the same number of parts are one
    /// form, which matches each part in any of their spellings: a path may be written with some
    /// parts long and some short. The longest first.
    fn merged(paths: impl IntoIterator<Item = String>) -> Vec<ProfileForm> {
        let mut forms: Vec<ProfileForm> = Vec::new();
        for form in paths.into_iter().filter_map(|p| ProfileForm::parse(&p)) {
            let same =
                |f: &&mut ProfileForm| f.drive == form.drive && f.parts.len() == form.parts.len();
            let Some(known) = forms.iter_mut().find(same) else {
                forms.push(form);
                continue;
            };
            for (names, name) in known.parts.iter_mut().zip(form.parts) {
                names.extend(name);
                names.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
                names.dedup();
            }
        }
        forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
        forms
    }

    /// The length in bytes of its longest spelling, a separator before each part.
    pub fn len(&self) -> usize {
        self.parts.iter().map(|names| 1 + names[0].len()).sum()
    }

    /// Whether it has no part (never, from [`ProfileForm::parse`]).
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// The end of this form in `s` from byte `i`, if it is there: an optional `\\?\` prefix,
    /// the drive (or, without a prefix, none), then each part, in any of its spellings, after a
    /// separator, in any letter case, a space also written `%20`; and, when the spelling is
    /// shorter than [`ANYWHERE_CHARS`], then a place where a name can't go on
    /// ([`name_ends_at`]). A separator is any run of `\` or
    /// `/`, so a path escaped once (JSON) or twice (`Debug` text inside a JSON line) matches
    /// too, and so does the prefix in any of those spellings.
    pub fn match_at(&self, s: &str, i: usize) -> Option<usize> {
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
        if let Some(drive) = self.drive {
            if b.get(j).map(u8::to_ascii_lowercase) == Some(drive) && b.get(j + 1) == Some(&b':') {
                j += 2;
            } else if prefixed {
                return None;
            }
        }
        let mut len = 0;
        for names in &self.parts {
            j += separator_at(b, j)?;
            let (end, name) = names
                .iter()
                .find_map(|name| Some((match_ignoring_case(s, j, name)?, name)))?;
            j = end;
            len += 1 + name.len();
        }
        (len >= ANYWHERE_CHARS || name_ends_at(s, j)).then_some(j)
    }
}

/// The user-profile folder in each spelling it is matched in: each part of its path in its long
/// form or its 8.3 short form.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    forms: Vec<ProfileForm>,
}

impl Profile {
    /// The profile folder `dir`, given in either form (none: nothing is matched), with its long
    /// and its 8.3 short name asked of Windows.
    pub fn of(dir: Option<&str>) -> Profile {
        Profile::with_forms(dir, long_name, short_name)
    }

    /// [`Profile::of`] with the long name of `dir` from `long` and its 8.3 short name from
    /// `short`. The form given is matched whatever they answer.
    pub fn with_forms(
        dir: Option<&str>,
        long: impl Fn(&str) -> Option<String>,
        short: impl Fn(&str) -> Option<String>,
    ) -> Profile {
        let spellings = dir.filter(|p| !p.trim().is_empty()).map(|dir| {
            let dir = dir.trim_start_matches(r"\\?\");
            [Some(dir.to_string()), long(dir), short(dir)]
        });
        Profile {
            forms: ProfileForm::merged(spellings.into_iter().flatten().flatten()),
        }
    }

    /// Whether no form is matched.
    pub fn is_empty(&self) -> bool {
        self.forms.is_empty()
    }

    /// The end of the profile folder in `s` from byte `i`, in any of its forms, if it starts
    /// there (at a separator or a drive letter).
    pub fn match_at(&self, s: &str, i: usize) -> Option<usize> {
        let b = s.as_bytes();
        let candidate = matches!(b.get(i), Some(b'\\' | b'/'))
            || (b.get(i).is_some_and(u8::is_ascii_alphabetic) && b.get(i + 1) == Some(&b':'));
        if !candidate {
            return None;
        }
        self.forms.iter().find_map(|f| f.match_at(s, i))
    }

    /// `s` with the profile folder, in every form it is matched in, as [`PROFILE`].
    pub fn text(&self, s: &str) -> String {
        if self.is_empty() {
            return s.to_string();
        }
        let mut out = String::with_capacity(s.len());
        let mut i = 0;
        while let Some(c) = s[i..].chars().next() {
            if let Some(end) = self.match_at(s, i) {
                out.push_str(PROFILE);
                i = end;
            } else {
                out.push(c);
                i += c.len_utf8();
            }
        }
        out
    }
}

/// The long name of the folder `dir`, asked of Windows; `None` when it can't answer.
pub fn long_name(dir: &str) -> Option<String> {
    let long = crate::fs::long_name(Path::new(dir)).ok()?;
    Some(long.to_string_lossy().into_owned())
}

/// The 8.3 short name of the folder `dir`, asked of Windows; `None` when it can't answer.
pub fn short_name(dir: &str) -> Option<String> {
    let short = crate::fs::short_name(Path::new(dir)).ok()?;
    Some(short.to_string_lossy().into_owned())
}

/// The folders of one PC a redaction hides by comparison, in every spelling it looks for: what
/// the core's redaction and the notes' scrub both work out before they read a text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KnownFolders {
    /// The user-profile folder.
    pub profile: Profile,
    /// The account name, 4 characters or more: the last part of the profile folder in its long
    /// form, its 8.3 short form and the form given.
    pub users: Vec<String>,
    /// The other names as given, each without a `\\?\` prefix (`\\?\UNC\` becoming the `\\` it
    /// stands for) and without separators at its end.
    pub names: Vec<String>,
    /// Those of the names that are a full path, with each part in every spelling known for it
    /// ([`folder_at`]).
    pub folders: Vec<ProfileForm>,
}

impl KnownFolders {
    /// The profile folder `profile_dir` and the folders (or any other names) `names`, each
    /// given in either form, with a folder's long name from `long` ([`long_name`]) and its 8.3
    /// short name from `short` ([`short_name`]). They are asked about the profile folder
    /// whatever its drive, and about one of `names` only when it is on a local drive
    /// ([`may_hand_on`], a drive's kind from `drive_kind`, [`crate::fs::drive_kind`]): the core
    /// works this out for every error it keeps, and must not wait for a network drive. One
    /// under the profile folder has that folder's spellings either way.
    pub fn with_forms(
        profile_dir: Option<&str>,
        names: &[String],
        long: impl Fn(&str) -> Option<String>,
        short: impl Fn(&str) -> Option<String>,
        drive_kind: impl Fn(char) -> DriveKind,
    ) -> KnownFolders {
        let given = profile_dir
            .map(|dir| dir.trim_start_matches(r"\\?\"))
            .filter(|dir| !dir.trim().is_empty());
        let (long_dir, short_dir) = (given.and_then(&long), given.and_then(&short));
        let profile = Profile::with_forms(given, |_| long_dir.clone(), |_| short_dir.clone());
        let mut users: Vec<String> = Vec::new();
        for user in profile
            .forms
            .iter()
            .filter_map(|f| f.parts.last())
            .flatten()
        {
            if user.chars().count() >= 4 && !users.contains(user) {
                users.push(user.clone());
            }
        }
        let names: Vec<String> = names.iter().map(|name| name_literal(name)).collect();
        let mut folders = Vec::new();
        for name in &names {
            let on_drive = is_drive_absolute(name);
            if !on_drive && !name.starts_with(['\\', '/']) {
                continue;
            }
            let mut spellings = vec![name.clone()];
            if on_drive && may_hand_on(name, &drive_kind, Vec::new) {
                spellings.extend([long(name), short(name)].into_iter().flatten());
            }
            if let Some(end) = profile.match_at(name, 0)
                && name[end..].starts_with(['\\', '/'])
            {
                let dirs = [given, long_dir.as_deref(), short_dir.as_deref()];
                let dirs = dirs.into_iter().flatten();
                spellings.extend(dirs.map(|dir| format!("{dir}{}", &name[end..])));
            }
            folders.extend(ProfileForm::merged(spellings));
        }
        KnownFolders {
            profile,
            users,
            names,
            folders,
        }
    }
}

/// The end of the longest of the known folders `folders` that starts at byte `i` of `s`: at its
/// drive letter, or at a separator when it has none (a share).
pub fn folder_at(folders: &[ProfileForm], s: &str, i: usize) -> Option<usize> {
    let on_drive = drive_at(s.as_bytes(), i);
    let here = folders.iter().filter(|f| f.drive.is_some() == on_drive);
    here.filter_map(|f| f.match_at(s, i)).max()
}

/// `name` as it is matched ([`KnownFolders::names`]).
fn name_literal(name: &str) -> String {
    const UNC: &str = r"\\?\UNC\";
    let name = match name.get(..UNC.len()) {
        Some(head) if head.eq_ignore_ascii_case(UNC) => format!(r"\\{}", &name[UNC.len()..]),
        _ => name.strip_prefix(r"\\?\").unwrap_or(name).to_string(),
    };
    name.trim_end_matches(['\\', '/']).to_string()
}

/// Whether a folder or file name can't go on at byte `j` of `s`: the end, a separator, or a
/// character that isn't a letter, a digit or `_` (a `.`, `-` or `~` only when no letter or
/// digit follows it): the profile folder's name followed by `2` is another folder.
fn name_ends_at(s: &str, j: usize) -> bool {
    let mut rest = s[j..].chars();
    let word = |c: char| c.is_alphanumeric() || c == '_';
    match rest.next() {
        None => true,
        Some(c) if word(c) => false,
        Some('.' | '-' | '~') => !rest.next().is_some_and(word),
        Some(_) => true,
    }
}

/// The length of the path separator at `j`: a run of `\` or `/` (one, or more when escaped).
pub fn separator_at(b: &[u8], j: usize) -> Option<usize> {
    let run = b
        .get(j..)?
        .iter()
        .take_while(|c| matches!(c, b'\\' | b'/'))
        .count();
    (run > 0).then_some(run)
}

/// The end of `word` in `s` from byte `j`, compared ignoring letter case; a space in `word`
/// also matches `%20`.
fn match_ignoring_case(s: &str, j: usize, word: &str) -> Option<usize> {
    let mut k = j;
    for want in word.chars() {
        let rest = s.get(k..)?;
        if want == ' ' && rest.starts_with("%20") {
            k += 3;
            continue;
        }
        let got = rest.chars().next()?;
        if !got.to_lowercase().eq(want.to_lowercase()) {
            return None;
        }
        k += got.len_utf8();
    }
    Some(k)
}

/// What a local path in a line becomes.
pub const PATH: &str = "<path>";
/// What a suite link that isn't kept becomes ([`without_paths`]).
pub const LINK: &str = "lil:<link>";

/// The extensions a path's last part may be kept with: programs and libraries,
/// model and data files, and the apps' own QML and JavaScript ([`kept_file_name`]).
pub const KEPT_EXTENSIONS: &[&str] = &[
    "exe",
    "dll",
    "safetensors",
    "gguf",
    "ckpt",
    "pt",
    "pth",
    "bin",
    "onnx",
    "json",
    "yaml",
    "toml",
    "qml",
    "js",
];

/// The last part of the path `path` (after its last `\` or `/`), trimmed, when it is a file
/// name with one of [`KEPT_EXTENSIONS`] (in any case); `None` for anything else, a folder, a
/// path that ends in a separator and a name with an encoded separator among them. Every place
/// that keeps a path's last part keeps it by this rule.
pub fn kept_file_name(path: &str) -> Option<&str> {
    let name = path.trim().rsplit(['\\', '/']).next()?.trim();
    let (stem, extension) = name.rsplit_once('.')?;
    let kept = !stem.trim().is_empty()
        && !has_separator(name)
        && KEPT_EXTENSIONS
            .iter()
            .any(|k| extension.eq_ignore_ascii_case(k));
    kept.then_some(name)
}

/// Whether `text` holds a path separator: `\`, `/`, or either percent-encoded (`%5C`, `%2F`, in
/// any case).
pub fn has_separator(text: &str) -> bool {
    text.contains(['\\', '/']) || {
        let lower = text.to_ascii_lowercase();
        lower.contains("%5c") || lower.contains("%2f")
    }
}

/// `line` with each path left out (QA-109, Appendix M "App reports"), the one rule for the
/// core and the apps (module docs). It cuts when unsure: cutting too much is the
/// safe side, a leaked name never is.
/// 1. The user-profile folder, in every form `profile` matches, becomes [`PROFILE`].
/// 2. **A Qt warning's location.** A line that starts with a location and then
///    `:<line>[:<col>]: ` (Qt prints `<location>:<line>[:<col>]: <message>`) loses the whole
///    location to one [`PATH`], whatever its names hold; a `qrc:` location that holds only what
///    a kept `qrc:` URL keeps (below), the app's own file, stays. The `:<line>[:<col>]: ` stays
///    and the message goes on by the rule below. A location is a `qrc:` or `file:` URL or a path
///    with a root (step 3); the line number after it is the first such one for a
///    Windows-shaped location (its names can't hold `:`), else the last on the line.
/// 3. **Links.** A word (text between white space, quotes, brackets, `<`, `>`, `,`, `;` and
///    `=`) that starts with a scheme is a link:
///    - an `http:` or `https:` address runs to white space or the line's end, whatever is glued
///      to it. It keeps its scheme and its host with its port; its user info (`user@`,
///      `user:pass@`) goes, and anything after the host becomes `/<path>` ([`PATH`]). When that
///      holds a separator, it is a path, and the cut runs on to the next clear break (below),
///      keeping of what it drops only an HTTP status and its reason (`404 Not Found`, Qt's
///      `server replied: Not Found`). White space between `://` and the first
///      `/`, `?` or `#`, which no valid authority holds, with an `@` after it on the line, may
///      be user info with a raw space, so it cuts the address from its scheme to the line's end;
///      so does an `@` after that first `/`, `?` or `#` with no white space before it (user
///      info that holds a raw `/`: `https://Sample%20Name:p/ss@h/x`), up to the next clear
///      break;
///    - a `qrc:` URL (the apps' own files) keeps its run of `A`-`Z`, `a`-`z`, `0`-`9`, `_`, `.`,
///      `/` and `-`, and what follows goes on by the rule;
///    - a suite link (`lil:`, and a channel's `lil-dev:` and `lil-test-…:`) keeps
///      `task/<token>`, `confirm/<token>` or `deny/<token>[/<token>]`, a token being a run of
///      `A`-`Z`, `a`-`z`, `0`-`9`, `_` and `-`, and what follows goes on by the rule; any other
///      becomes [`LINK`], and, when it holds a separator, the cut runs on to the next clear
///      break;
///    - any other scheme with `//` (`smb://…`, `ftp://…`, `file://host/…`) is a path from its
///      word's start.
/// 4. **Paths.** Each other path becomes [`PATH`], from where it starts to the next clear break.
///    A separator is `\`, `/`, `%5C` or `%2F` (any case).
///    - **A root.** A drive (`C:\`, `C:/`), `\\` (a share, `\\?\`), `file:` in any case and
///      no space, or an environment variable followed by a separator (`%APPDATA%\`) or that
///      is [`PROFILE`], after any character that isn't a letter, a digit or `_` (`Error:D:\…`,
///      `->D:\…`, `/C:/…`); [`PROFILE`] anywhere, and a capital drive with `\` after a
///      lowercase letter or a digit too (`abc%USERPROFILE%\…`, `Err1D:\…`); a lone `/` or
///      `\` only right after a clear break: the line's start, a tab, `"` or `: `.
///      After anything else a name may end there (`Sample (\x`,
///      `Sample Name /x`), so it is a path with no root.
///    - **No root.** A word that holds a separator and has no root before its first one is a
///      relative path or a slash word (`models\loras\x.safetensors`, `and/or`, `12/20`). Its
///      start is unknown (`Loading Sample Name\x`, `C:Sample Name\x`), so its cut starts right
///      after the last clear break before it: the line's start, a tab, `: ` or `"`; never
///      before the end of an earlier cut, which it then joins. Every word in between goes; no
///      quote or bracket a name may hold stops it.
///    - **Where it ends.** At the end of the line, or a tab; for a path right after a `"`, at
///      the next `"`; and, past a Windows-shaped path's root (a drive, a share, `\\?\`,
///      `%VAR%`, `file:` with a drive or `%VAR%`), at any of `<>|?*"` and a `:` that a digit,
///      white space or the line's end follows (`Main.qml:7:3:`, `x.png: denied`), none of
///      which a Windows name may hold. Anything else may be part of a name (`Sample, Name`,
///      `Project - Client`, `1) Intake`, `'Til`, and `: ` on other systems), so everything up
///      to the break goes, the words after the path among them. White space and punctuation
///      right before the break (`,`, `;`, `.`, `!`, and a `)`, `]` or `}` the cut didn't open)
///      stay outside.
pub fn without_paths(line: &str, profile: &Profile) -> String {
    let text = profile.text(line);
    let out = cut_paths(&text, None);
    // Every test of the rule checks the marked variant too.
    #[cfg(test)]
    {
        let (marked, cuts) = without_paths_marked(&text);
        assert_eq!(marked, out, "the marked variant of {line:?}");
        for r in &cuts.placed {
            assert!(
                [PATH, LINK].contains(&&out[r.clone()]),
                "{line:?}: {r:?} in {out:?}"
            );
        }
        // Between the edits, the text is copied as it is.
        let (mut last, mut at) = (0, 0);
        for &(start, end, len) in &cuts.edits {
            assert!(start >= last && end >= start, "{line:?}: {cuts:?}");
            assert_eq!(
                &text[last..start],
                &out[at..at + start - last],
                "{line:?}: {cuts:?}"
            );
            at += start - last + len;
            last = end;
        }
        assert_eq!(&text[last..], &out[at..], "{line:?}: {cuts:?}");
    }
    out
}

/// What [`without_paths_marked`] changed in a line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cuts {
    /// Each change, in order: bytes `start..end` of the line became `len` bytes.
    pub edits: Vec<(usize, usize, usize)>,
    /// Where each [`PATH`] and [`LINK`] the rule put in is, in bytes of its result: one per
    /// cut, a cut that joins the one before it none.
    pub placed: Vec<std::ops::Range<usize>>,
}

/// [`without_paths`] of a line whose profile folder is already replaced (the caller's own
/// redaction did it), with what it changed: the same text, and its [`Cuts`] (the diagnostics
/// bundle's preview marks them, Appendix M "Bundles and the redaction preview").
pub fn without_paths_marked(line: &str) -> (String, Cuts) {
    let mut cuts = Cuts::default();
    let out = cut_paths(line, Some(&mut cuts));
    (out, cuts)
}

/// Records [`Cuts`] as [`cut_paths`] makes them.
struct Recorder<'a>(Option<&'a mut Cuts>);

impl Recorder<'_> {
    /// Bytes `start..end` of the line became `out[from..]`; a placeholder in it is at `at`
    /// (bytes of `out`), if one is.
    fn edit(&mut self, start: usize, end: usize, out: &str, from: usize, at: Option<usize>) {
        let Some(cuts) = self.0.as_deref_mut() else {
            return;
        };
        cuts.edits.push((start, end, out.len() - from));
        if let Some(at) = at {
            let placeholder = if out[at..].starts_with(LINK) {
                LINK
            } else {
                PATH
            };
            cuts.placed.push(at..at + placeholder.len());
        }
    }

    /// A cut of bytes `start..end` of the line that joins the one before it: that one runs on
    /// to `end` when it ends at `start`.
    fn join(&mut self, start: usize, end: usize) {
        let Some(cuts) = self.0.as_deref_mut() else {
            return;
        };
        match cuts.edits.last_mut() {
            Some(last) if last.1 == start => last.1 = end,
            _ => cuts.edits.push((start, end, 0)),
        }
    }
}

/// [`without_paths`] after its step 1, its changes recorded in `cuts` when given.
fn cut_paths(s: &str, cuts: Option<&mut Cuts>) -> String {
    let mut rec = Recorder(cuts);
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    // From `floor` on, `out` (from `out_floor` on) holds `s` as it is: a cut may reach back
    // that far, no further.
    let mut floor = 0;
    let mut out_floor = 0;
    while let Some(c) = s[i..].chars().next() {
        if (i == 0 || s[..i].ends_with(['\n', '\r']))
            && let Some(at) = qt_location(s, i)
        {
            if at.kept {
                out.push_str(&s[i..at.end]);
            } else {
                let from = out.len();
                out.push_str(PATH);
                rec.edit(i, at.end, &out, from, Some(from));
            }
            out.push_str(&s[at.end..at.message]);
            i = at.message;
            (floor, out_floor) = (i, out.len());
            continue;
        }
        if splits_word(c) {
            out.push(c);
            i += c.len_utf8();
            continue;
        }
        let word_end = s[i..].find(splits_word).map_or(s.len(), |n| i + n);
        let word = &s[i..word_end];
        let start = match link(word) {
            Some(Link::Web) => {
                let (from, start) = (out.len(), i);
                i = web(s, i, &mut out);
                if out[from..] != s[start..i] {
                    let at = out[from..].find(PATH).map(|k| from + k);
                    rec.edit(start, i, &out, from, at);
                }
                (floor, out_floor) = (i, out.len());
                continue;
            }
            Some(Link::Kept(n)) => {
                out.push_str(&s[i..i + n]);
                i += n;
                continue;
            }
            Some(Link::Suite) => {
                let from = out.len();
                out.push_str(LINK);
                let start = i;
                i = if has_separator(word) {
                    path_end(s, i)
                } else {
                    word_end
                };
                rec.edit(start, i, &out, from, Some(from));
                (floor, out_floor) = (i, out.len());
                continue;
            }
            Some(Link::Cut) => Some(i),
            None => match word
                .char_indices()
                .map(|(k, _)| i + k)
                .find(|&at| path_starts(s, at))
            {
                Some(at) if !has_separator(&s[i..at]) => Some(at),
                _ if has_separator(word) => Some(reach_back(s, floor, i)),
                _ => None,
            },
        };
        match start {
            Some(start) => {
                if start < i {
                    out.truncate(out_floor + (start - floor));
                } else {
                    out.push_str(&s[i..start]);
                }
                // A cut that reaches back to the one before it joins it.
                let from = out.len();
                let joins = start == floor && out.ends_with(PATH);
                if !joins {
                    out.push_str(PATH);
                }
                i = path_end(s, start);
                if joins {
                    rec.join(start, i);
                } else {
                    rec.edit(start, i, &out, from, Some(from));
                }
                (floor, out_floor) = (i, out.len());
            }
            None => {
                out.push_str(word);
                i = word_end;
            }
        }
    }
    out
}

/// Whether `c` ends a word ([`without_paths`]).
fn splits_word(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\'' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | ',' | ';' | '='
        )
}

/// What a word with a URL scheme is ([`without_paths`] step 3).
enum Link {
    /// An `http:` or `https:` address: its scheme and host kept ([`web`]).
    Web,
    /// A `qrc:` URL or a suite link with a verb it keeps: this many bytes of it stay.
    Kept(usize),
    /// Any other suite link: it becomes [`LINK`].
    Suite,
    /// Any other URL: cut like a path from the word's start.
    Cut,
}

/// What `word` is, if it starts with a URL scheme (two or more of a letter first, then
/// letters, digits, `+`, `-` or `.`, then `:` and more) and is a link: `http(s)://`, `qrc:/`, a
/// suite link (`lil:`, or a channel's: `lil-dev:`, `lil-test-…:`), or any other scheme with
/// `://` ([`without_paths`] step 3). A word with only `:/` after a word (`cwd:/Users/x`) is
/// none.
fn link(word: &str) -> Option<Link> {
    let (scheme, rest) = word.split_once(':')?;
    let is_scheme = scheme.len() >= 2
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if !is_scheme || rest.is_empty() {
        return None;
    }
    let is = |name: &str| scheme.eq_ignore_ascii_case(name);
    // The run of `rest` from byte `from` on that `keep` takes.
    let run = |from: usize, keep: fn(u8) -> bool| {
        from + rest.bytes().skip(from).take_while(|b| keep(*b)).count()
    };
    let token = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-');
    let suite = is("lil")
        || is("lil-dev")
        || scheme
            .get(..9)
            .is_some_and(|p| p.eq_ignore_ascii_case("lil-test-"));
    if suite {
        let Some(verb) = ["task/", "confirm/", "deny/"]
            .into_iter()
            .find(|verb| rest.starts_with(verb))
        else {
            return Some(Link::Suite);
        };
        let mut kept = run(verb.len(), token);
        // `deny/<confirmation id>/<token>`.
        if verb == "deny/" && rest[kept..].starts_with('/') {
            kept = run(kept + 1, token);
        }
        return Some(Link::Kept(scheme.len() + 1 + kept));
    }
    if (is("http") || is("https")) && rest.starts_with("//") {
        Some(Link::Web)
    } else if is("qrc") && rest.starts_with('/') {
        let qrc = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b'-');
        Some(Link::Kept(scheme.len() + 1 + run(0, qrc)))
    } else {
        rest.starts_with("//").then_some(Link::Cut)
    }
}

/// The web address that starts at byte `start` of `s` as it is kept, pushed to `out`
/// ([`without_paths`] step 3): its scheme and host (with its port), its user info left out,
/// and `/<path>` for anything after the host up to white space or the line's end (white space
/// and punctuation right before it stay outside). Returns where the text goes on: after the
/// address, or, when what follows the host holds a separator, at the next clear break; of the
/// text that cut drops, only an HTTP status and its reason are kept ([`http_status`]). White
/// space before the first `/`, `?` or `#` after `://` (or the line's
/// end), which no valid authority holds, followed by an `@` on the line, may be user info with
/// a raw space (`https://Sample Name:p/ss@host/x`), so the address is cut from its scheme to
/// the line's end. An `@` after the first `/`, `?` or `#` after `://`, in the address's run of
/// text with no white space, may end user info that holds a raw `/`, `?` or `#`
/// (`https://Sample%20Name:p/ss@host/x`), so the address is cut from its scheme, up to the next
/// clear break. A valid address followed by text, which holds no `@`, stays.
fn web(s: &str, start: usize, out: &mut String) -> usize {
    let host_from = start + s[start..].find("://").map_or(0, |n| n + 3);
    let line_end = s[start..].find(['\n', '\r']).map_or(s.len(), |n| start + n);
    let line = &s[host_from..line_end];
    let authority = &line[..line.find(['/', '?', '#']).unwrap_or(line.len())];
    if let Some(space) = authority.find(char::is_whitespace)
        && line[space..].contains('@')
    {
        out.push_str(PATH);
        return line_end;
    }
    let extent_end = s[start..]
        .find(char::is_whitespace)
        .map_or(s.len(), |n| start + n);
    let end = start + trimmed_len(&s[start..extent_end]);
    // The authority: up to the first `/`, `\`, `?` or `#`; its user info up to its last `@`.
    let authority = s[host_from..end]
        .find(['/', '\\', '?', '#'])
        .map_or(end, |n| host_from + n);
    // An `@` after the authority's end, in the same run: the user info held a raw `/`, `?` or
    // `#` (`https://Sample%20Name:p/ss@h/x`), so what looks like the host may be its user name.
    if s[authority..end].contains('@') {
        out.push_str(PATH);
        let cut_end = path_end(s, host_from).max(end);
        out.push_str(&http_status(&s[end..cut_end]));
        return cut_end;
    }
    let host = s[host_from..authority]
        .rfind('@')
        .map_or(host_from, |n| host_from + n + 1);
    let host_end = host + host_len(&s[host..authority]);
    out.push_str(&s[start..host_from]);
    out.push_str(&s[host..host_end]);
    let rest = &s[host_end..end];
    if rest.is_empty() || rest == "/" {
        out.push_str(rest);
        return end;
    }
    out.push('/');
    out.push_str(PATH);
    if !has_separator(rest) {
        return end;
    }
    let cut_end = path_end(s, host_end);
    out.push_str(&http_status(&s[end..cut_end]));
    cut_end
}

/// The standard HTTP reason phrases (RFC 9110 and the registry's others), longest first so a
/// longer one wins.
const HTTP_REASONS: &[&str] = &[
    "Request Header Fields Too Large",
    "Network Authentication Required",
    "Unavailable For Legal Reasons",
    "Proxy Authentication Required",
    "Non-Authoritative Information",
    "HTTP Version Not Supported",
    "Unprocessable Content",
    "Unprocessable Entity",
    "Unsupported Media Type",
    "Internal Server Error",
    "Precondition Required",
    "Range Not Satisfiable",
    "Insufficient Storage",
    "Switching Protocols",
    "Method Not Allowed",
    "Temporary Redirect",
    "Permanent Redirect",
    "Precondition Failed",
    "Misdirected Request",
    "Service Unavailable",
    "Expectation Failed",
    "Content Too Large",
    "Payload Too Large",
    "Too Many Requests",
    "Failed Dependency",
    "Moved Permanently",
    "Multiple Choices",
    "Upgrade Required",
    "Payment Required",
    "Not Implemented",
    "Partial Content",
    "Gateway Timeout",
    "Request Timeout",
    "Length Required",
    "Not Acceptable",
    "Reset Content",
    "Not Modified",
    "URI Too Long",
    "Unauthorized",
    "Bad Request",
    "Bad Gateway",
    "No Content",
    "Not Found",
    "See Other",
    "Forbidden",
    "Too Early",
    "Continue",
    "Accepted",
    "Conflict",
    "Created",
    "Locked",
    "Found",
    "Gone",
    "OK",
];

/// What of `dropped`, the text a web address's cut takes, is kept after it:
/// each HTTP status code (`100` to `599`, a word of its own) with the standard reason phrase
/// right after it, and each `server replied: <reason>` (Qt's words) with a standard reason
/// phrase; each written as the fixed text, with a space before it. Nothing else of `dropped`.
fn http_status(dropped: &str) -> String {
    // The standard reason phrase at the start of `text`, as a whole word.
    let reason = |text: &str| {
        HTTP_REASONS.iter().copied().find(|r| {
            text.get(..r.len())
                .is_some_and(|t| t.eq_ignore_ascii_case(r))
                && !text[r.len()..].starts_with(|c: char| c.is_alphanumeric())
        })
    };
    let b = dropped.as_bytes();
    let mut kept = String::new();
    let mut i = 0;
    while i < b.len() {
        let rest = &dropped[i..];
        let word_start = i == 0 || !b[i - 1].is_ascii_alphanumeric();
        if word_start
            && rest
                .get(..15)
                .is_some_and(|t| t.eq_ignore_ascii_case("server replied:"))
        {
            if let Some(r) = reason(rest[15..].trim_start()) {
                kept.push_str(" server replied: ");
                kept.push_str(r);
            }
            i += 15;
            continue;
        }
        let digits = b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
        if word_start
            && digits == 3
            && (b'1'..=b'5').contains(&b[i])
            && !b.get(i + 3).is_some_and(u8::is_ascii_alphanumeric)
        {
            kept.push(' ');
            kept.push_str(&rest[..3]);
            if let Some(r) = rest[3..].strip_prefix(' ').and_then(reason) {
                kept.push(' ');
                kept.push_str(r);
            }
        }
        i += digits.max(1);
        while i < b.len() && !dropped.is_char_boundary(i) {
            i += 1;
        }
    }
    kept
}

/// The length of the host and port `authority` starts with: a name of letters, digits, `.`, `-`
/// and `_`, or `[`…`]` (an IPv6 address), then `:` and digits.
fn host_len(authority: &str) -> usize {
    let mut n = if authority.starts_with('[') {
        authority.find(']').map_or(0, |k| k + 1)
    } else {
        authority
            .find(|c: char| !(c.is_alphanumeric() || matches!(c, '.' | '-' | '_')))
            .unwrap_or(authority.len())
    };
    let b = authority.as_bytes();
    if b.get(n) == Some(&b':') {
        let digits = b[n + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 {
            n += 1 + digits;
        }
    }
    n
}

/// Whether `c` can be part of a word: a letter, a digit or `_`.
fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether a path starts at byte `i` of `s` at a root ([`without_paths`] step 4).
fn path_starts(s: &str, i: usize) -> bool {
    let b = s.as_bytes();
    let before = s[..i].chars().next_back();
    let sep = |at: usize| matches!(b.get(at), Some(b'\\' | b'/'));
    if before.is_some_and(word_char) {
        // Glued to a word: the profile's placeholder, or a capital drive with `\` after a
        // lowercase letter or a digit (`abcC:\`, `Err1D:\`; never `ERROR:\n`).
        return s[i..].starts_with(PROFILE)
            || (b[i].is_ascii_uppercase()
                && b.get(i + 1) == Some(&b':')
                && b.get(i + 2) == Some(&b'\\')
                && !before.is_some_and(|c| c.is_ascii_uppercase()));
    }
    let rest = &b[i..];
    // `file:` and something (not the word "file:" in a sentence).
    if (rest.len() > 5
        && rest[..5].eq_ignore_ascii_case(b"file:")
        && !rest[5].is_ascii_whitespace())
        || rest.starts_with(br"\\?\")
        || rest.starts_with(br"\\.\")
        || drive_at(b, i)
        || (rest.starts_with(b"/") && drive_at(b, i + 1))
        || (rest.starts_with(br"\\") && b.get(i + 2).is_some_and(|c| !c.is_ascii_whitespace()))
        || variable_at(s, i).is_some()
    {
        return true;
    }
    // A lone `\` or `/` is a root only right after a clear break: the line's
    // start, a tab, `"` or `: `. After anything else, a name may end there (`Sample (\x`,
    // `Sample Name /x`), so the path reaches back to the break before it.
    let after_break = match before {
        None => true,
        Some(c) => matches!(c, '\n' | '\r' | '\t' | '"') || (c == ' ' && s[..i - 1].ends_with(':')),
    };
    after_break && sep(i) && b.get(i + 1).is_some_and(|c| !c.is_ascii_whitespace())
}

/// Whether a drive and a separator (`C:\`, `c:/`) are at byte `at` of `b`.
fn drive_at(b: &[u8], at: usize) -> bool {
    b.get(at).is_some_and(u8::is_ascii_alphabetic)
        && b.get(at + 1) == Some(&b':')
        && matches!(b.get(at + 2), Some(b'\\' | b'/'))
}

/// The end of the environment variable at byte `at` of `s` when it starts a path: [`PROFILE`],
/// or `%NAME%` and a separator.
fn variable_at(s: &str, at: usize) -> Option<usize> {
    if s[at..].starts_with(PROFILE) {
        return Some(at + PROFILE.len());
    }
    let b = s.as_bytes();
    if b.get(at) != Some(&b'%') {
        return None;
    }
    let name = b[at + 1..]
        .iter()
        .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_')
        .count();
    let close = at + 1 + name;
    (name > 0 && b.get(close) == Some(&b'%') && matches!(b.get(close + 1), Some(b'\\' | b'/')))
        .then_some(close + 1)
}

/// The end of the root of a Windows-shaped path that starts at byte `start` of `s`, if it is
/// one: a drive (`C:\`, glued `abcC:\` too), a share (`\\nas\`), `\\?\` or `\\.\` (with
/// `UNC\` or a drive after it), `/C:/`, `%VAR%\` or [`PROFILE`], and `file:` with a drive or
/// a variable after its slashes (`file:///C:/`, `file:/C:/`, `file://localhost/C:/`,
/// `file:///%USERPROFILE%/`). Past it, the path's names can't hold `<>:"|?*`. A POSIX path,
/// a relative one and `file://host/` are none.
fn windows_root(s: &str, start: usize) -> Option<usize> {
    let b = s.as_bytes();
    let starts = |at: usize, with: &str| {
        b.get(at..at + with.len())
            .is_some_and(|got| got.eq_ignore_ascii_case(with.as_bytes()))
    };
    let mut j = start;
    if starts(j, "file:") {
        j += 5;
        let slashes = separator_at(b, j).unwrap_or(0);
        j += slashes;
        if slashes == 2 && starts(j, "localhost") {
            j += 9 + separator_at(b, j + 9)?;
        }
        return if drive_at(b, j) {
            Some(j + 2)
        } else {
            variable_at(s, j)
        };
    }
    if starts(j, r"\\?\") || starts(j, r"\\.\") {
        j += 4;
        return Some(if starts(j, r"UNC\") {
            j + 4
        } else if drive_at(b, j) {
            j + 2
        } else {
            j
        });
    }
    if starts(j, r"\\") {
        return Some(j + 2);
    }
    if drive_at(b, j) {
        return Some(j + 2);
    }
    if b.get(j) == Some(&b'/') && drive_at(b, j + 1) {
        return Some(j + 3);
    }
    variable_at(s, j)
}

/// A Qt warning's location at the start of a line ([`without_paths`] step 2).
struct QtLocation {
    /// Where the location ends: at the `:` before its line number.
    end: usize,
    /// Where its message starts, after `:<line>[:<col>]: `.
    message: usize,
    /// Whether it stays (a `qrc:` URL that holds only what a kept one keeps).
    kept: bool,
}

/// The Qt warning location that starts the line at byte `start` of `s`, if the line is
/// `<location>:<line>[:<col>]: <message>` (or ends after the line number) and the location is
/// a `qrc:` or `file:` URL or a path with a root.
fn qt_location(s: &str, start: usize) -> Option<QtLocation> {
    let line_end = s[start..].find(['\n', '\r']).map_or(s.len(), |n| start + n);
    let qrc = s
        .get(start..start + 4)
        .is_some_and(|w| w.eq_ignore_ascii_case("qrc:"));
    if !qrc && !path_starts(s, start) {
        return None;
    }
    let windows = windows_root(s, start);
    let from = windows.unwrap_or(start + 1);
    // Each mark, after the one before it (`:7:3: ` holds `:3: ` too).
    let mut marks = Vec::new();
    let mut at = from;
    while at < line_end {
        match line_mark(s, at, line_end) {
            Some(message) => {
                marks.push((at, message));
                at = message;
            }
            None => at += 1,
        }
    }
    let (end, message) = if qrc || windows.is_some() {
        *marks.first()?
    } else {
        *marks.last()?
    };
    // A `qrc:` location stays when it holds only what a kept `qrc:` URL keeps.
    let kept = qrc && matches!(link(&s[start..end]), Some(Link::Kept(n)) if n == end - start);
    Some(QtLocation { end, message, kept })
}

/// Where the message starts if `:<line>[:<col>]: ` (or `:<line>[:<col>]` and the line's end at
/// `line_end`) is at byte `at` of `s`.
fn line_mark(s: &str, at: usize, line_end: usize) -> Option<usize> {
    let b = s.as_bytes();
    let digits = |from: usize| {
        b[from..line_end]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count()
    };
    if b.get(at) != Some(&b':') {
        return None;
    }
    let mut j = at + 1;
    let n = digits(j);
    if n == 0 {
        return None;
    }
    j += n;
    if b.get(j) == Some(&b':') && digits(j + 1) > 0 {
        j += 1 + digits(j + 1);
    }
    if j == line_end {
        return Some(j);
    }
    if b.get(j) != Some(&b':') {
        return None;
    }
    if j + 1 == line_end {
        return Some(j + 1);
    }
    (b.get(j + 1) == Some(&b' ')).then_some(j + 2)
}

/// Where the cut for a word with no root at byte `word` of `s` starts ([`without_paths`] step
/// 4): right after the last clear break before it, which is the line's start, a tab, `: ` or
/// `"`; never before `floor`, the end of an earlier cut. White space right after the break
/// stays.
fn reach_back(s: &str, floor: usize, word: usize) -> usize {
    let back = s[floor..word]
        .char_indices()
        .rev()
        .find_map(|(k, c)| {
            let at = floor + k;
            let breaks =
                matches!(c, '\n' | '\r' | '\t' | '"') || (c == ':' && s[at + 1..].starts_with(' '));
            breaks.then_some(at + c.len_utf8())
        })
        .unwrap_or(floor);
    back + s[back..word].len() - s[back..word].trim_start().len()
}

/// Where a path that starts at byte `start` of `s` ends: at the next clear break
/// ([`without_paths`] step 4).
fn path_end(s: &str, start: usize) -> usize {
    // The line's end or a tab, or past a Windows-shaped path's root a character its names
    // can't hold. After a `"`, the next `"` too, which nothing past it comes before: a line of
    // quoted paths is then read once, not once for each path.
    let quoted = s[..start].ends_with('"');
    let mut end = s[start..]
        .find(|c| {
            #[cfg(test)]
            tests::looked_at();
            matches!(c, '\n' | '\r' | '\t') || (quoted && c == '"')
        })
        .map_or(s.len(), |n| start + n);
    if let Some(root) = windows_root(s, start) {
        let b = s.as_bytes();
        if let Some(n) = s.get(root..end).and_then(|names| {
            names.char_indices().find_map(|(k, c)| {
                let at = root + k;
                let colon = c == ':'
                    && b.get(at + 1)
                        .is_none_or(|n| n.is_ascii_digit() || n.is_ascii_whitespace());
                (matches!(c, '<' | '>' | '|' | '?' | '*' | '"') || colon).then_some(at)
            })
        }) {
            end = n;
        }
    }
    start + trimmed_len(&s[start..end])
}

/// The length of `path` without what ends it rather than belongs to it: white space, `,`, `;`,
/// `.`, `!`, an opening `(`, `[` or `{`, and a `)`, `]` or `}` it didn't open.
fn trimmed_len(path: &str) -> usize {
    let mut p = path;
    loop {
        let Some(last) = p.chars().next_back() else {
            return 0;
        };
        let opens = |o: char| p.chars().filter(|c| *c == o).count();
        let unopened = match last {
            ')' => opens('(') < opens(')'),
            ']' => opens('[') < opens(']'),
            '}' => opens('{') < opens('}'),
            ',' | ';' | '.' | '!' | '(' | '[' | '{' => true,
            c if c.is_whitespace() => true,
            _ => false,
        };
        if !unopened {
            return p.len();
        }
        p = &p[..p.len() - last.len_utf8()];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A profile folder one level down, so its 8.3 form sits under a placeholder name.
    const LONG: &str = r"C:\Users\Fake\Fake User";
    const SHORT: &str = r"C:\Users\Fake\FAKEUS~1";

    fn profile() -> Profile {
        Profile::with_forms(Some(LONG), |_| None, |_| Some(SHORT.to_string()))
    }

    thread_local! {
        static LOOKED_AT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// Counts a character [`path_end`] looks at for a path's end.
    pub(super) fn looked_at() {
        LOOKED_AT.set(LOOKED_AT.get() + 1);
    }

    /// A line of quoted paths takes work that grows with its length, not with its square: each
    /// path's end is looked for up to its closing quote, never to the line's end.
    #[test] // spec: ARCH-121
    fn a_long_line_of_quoted_paths_is_read_once() {
        let n = 2000;
        for path in [
            r"C:\Models\Sample Name.png",
            "/srv/models/sample",
            r"img\sample 1.png",
        ] {
            let line = vec![format!("\"{path}\""); n].join(", ");
            LOOKED_AT.set(0);
            assert_eq!(
                without_paths(&line, &profile()),
                vec!["\"<path>\""; n].join(", ")
            );
            assert!(
                LOOKED_AT.get() <= 2 * line.len(),
                "{path}: {} characters looked at in a line of {}",
                LOOKED_AT.get(),
                line.len()
            );
        }
    }

    #[test] // spec: ARCH-121
    fn profile_forms_parse() {
        assert_eq!(
            ProfileForm::parse(r"C:\Users\Fake"),
            Some(ProfileForm {
                drive: Some(b'c'),
                parts: vec![vec!["Users".into()], vec!["Fake".into()]]
            })
        );
        assert_eq!(ProfileForm::parse(r"C:\"), None);
    }

    /// The profile folder in its long and 8.3 forms, any case and separator, a space as `%20`,
    /// with a `\\?\` prefix, escaped once or twice: its placeholder, and nothing else.
    #[test] // spec: QA-118, ARCH-121
    fn the_profile_is_matched_in_every_spelling() {
        let p = profile();
        // The file URL's spelling of the long form, a space as `%20`.
        let encoded = format!("file:///{}", LONG.replace('\\', "/").replace(' ', "%20"));
        for spelled in [
            LONG.to_string(),
            LONG.to_lowercase().replace('\\', "/"),
            encoded,
            format!(r"\\?\{LONG}"),
            LONG.replace('\\', r"\\"),
            SHORT.to_string(),
            SHORT.to_lowercase(),
        ] {
            let text = p.text(&format!("at {spelled}\\x.txt"));
            assert!(text.contains(PROFILE), "{spelled}: {text}");
            assert!(!text.to_lowercase().contains("fake"), "{spelled}: {text}");
        }
    }

    /// The folders under `<drive>:\Users` made up for the tests of [`KnownFolders`], each part
    /// in its long form and its 8.3 short form: the profile folder, and a folder two below it.
    const PARTS: [[&str; 2]; 3] = [
        ["Long Profile Name", "LONGPR~1"],
        ["Middle Long Folder", "MIDDLE~1"],
        ["Deep Config Folder", "DEEPCO~1"],
    ];

    /// The first `depth` of [`PARTS`] on `drive`, part `i` in its short form when bit `i` of
    /// `short` is set.
    fn made_up(drive: char, depth: usize, short: usize) -> String {
        (0..depth).fold(format!(r"{drive}:\Users"), |dir, i| {
            format!(r"{dir}\{}", PARTS[i][short >> i & 1])
        })
    }

    /// The known folders for `profile` and `names` where every drive is of `kind`, with
    /// [`made_up`] answers for Windows, and the folders it was asked about.
    fn known(profile: &str, names: &[String], kind: DriveKind) -> (KnownFolders, Vec<String>) {
        let asked = std::cell::RefCell::new(Vec::new());
        let answer = |dir: &str, short: usize| {
            asked.borrow_mut().push(dir.to_string());
            let drive = dir.chars().next().unwrap();
            Some(made_up(drive, dir.split('\\').count() - 2, short))
        };
        let known = KnownFolders::with_forms(
            Some(profile),
            names,
            |dir| answer(dir, 0),
            |dir| answer(dir, 7),
            |_| kind,
        );
        (known, asked.into_inner())
    }

    /// The profile folder, the account name and a folder under it are found with each part in
    /// either form, whichever forms are given; the longest folder wins, and only a path that
    /// starts at the drive is the folder.
    #[test] // spec: ARCH-121
    fn known_folders_are_found_with_each_part_in_either_form() {
        for given in 0..8 {
            let name = made_up('C', 3, given);
            let names = [made_up('C', 2, 7 - given), name.clone()];
            let (known, _) = known(&made_up('C', 1, given), &names, DriveKind::Fixed);
            assert_eq!(known.users, ["Long Profile Name", "LONGPR~1"], "{name}");
            for short in 0..8 {
                let profile = made_up('C', 1, short);
                assert_eq!(known.profile.match_at(&profile, 0), Some(profile.len()));
                let folder = made_up('C', 3, short);
                let end = folder_at(&known.folders, &format!(r"{folder}\x"), 0);
                assert_eq!(end, Some(folder.len()), "{name} given, {folder}");
                assert_eq!(folder_at(&known.folders, &folder[2..], 0), None);
                assert_eq!(folder_at(&known.folders, &format!(r"{profile}\x"), 0), None);
            }
        }
    }

    /// Windows is asked about a folder only when its drive is a local one, and about the
    /// profile folder whatever its drive. A folder it isn't asked about is found as given, and
    /// under the profile folder after either form of that one.
    #[test] // spec: ARCH-121
    fn windows_is_asked_only_about_a_folder_on_a_local_drive() {
        for (kind, local) in [
            (DriveKind::Fixed, true),
            (DriveKind::Removable, true),
            (DriveKind::Remote, false),
            (DriveKind::Unknown, false),
            (DriveKind::NoRootDir, false),
        ] {
            let (profile, name) = (made_up('Z', 1, 0), made_up('Z', 3, 0));
            let (known, asked) = known(&profile, std::slice::from_ref(&name), kind);
            let mut want = vec![profile.clone(), profile];
            if local {
                want.extend([name.clone(), name.clone()]);
            }
            assert_eq!(asked, want, "{kind:?}");
            for (short, found) in [(0, true), (1, true), (7, local)] {
                let folder = made_up('Z', 3, short);
                let end = folder_at(&known.folders, &folder, 0);
                assert_eq!(end, found.then_some(folder.len()), "{kind:?}: {folder}");
            }
        }
    }

    /// The marked variant makes the rule's text, with one placed [`PATH`] or [`LINK`] per cut
    /// and its edits in order (every other test of the rule checks the same through
    /// [`without_paths`]).
    #[test] // spec: QA-121
    fn the_marked_variant_matches_the_rule() {
        for (line, placed) in [
            (r"open D:\Sample\x.png: denied", 1),
            ("lil:open and https://h.example/a/b c", 2),
            ("lil:open/x and https://h.example/a/b c", 1),
            ("qrc:/a/Main.qml:7: x D:\\Sample\\y", 1),
            ("no path here", 0),
            ("x/y and D:\\z", 1),
        ] {
            let plain = without_paths(line, &Profile::default());
            let (marked, cuts) = without_paths_marked(line);
            assert_eq!(marked, plain, "{line}");
            assert_eq!(cuts.placed.len(), placed, "{line}: {cuts:?}");
        }
    }

    /// QA-118, QA-109: each local path is left out, in every spelling of the profile and
    /// outside it, wherever it starts (after a `:`, a `>` or a non-ASCII character too), up to
    /// the next clear break.
    #[test] // spec: QA-118, QA-109
    fn every_local_path_is_left_out() {
        let p = profile();
        let cut = |line: &str| without_paths(line, &p);
        for (line, want) in [
            (
                r"C:\Users\Fake\Fake User\Documents\a b.qml:7: denied",
                "<path>:7: denied",
            ),
            (r"c:/users/fake/fake user/x/Main.qml", "<path>"),
            (r"C:\Users\Fake\FAKEUS~1\x.txt is gone", "<path>"),
            (r"cwd is C:\Users\Fake\FAKEUS~1", "cwd is <path>"),
            (
                r"cwd is C:\Users\Fake\Fake User and nothing else",
                "cwd is <path>",
            ),
            (r#"home "C:/Users/Fake/Fake User/""#, r#"home "<path>""#),
            (
                r#"Unable to open default EUDC font: "C:\Windows\Fonts\EUDC.TTE""#,
                r#"Unable to open default EUDC font: "<path>""#,
            ),
            (
                r"QFile::open: cannot open D:\Work\Client Files\notes.txt",
                "QFile::open: cannot open <path>",
            ),
            (r"copy D:/a/x.png to \\nas\share\y.png", "copy <path>"),
            (r"--dir=C:\cache\ failed", "--dir=<path>"),
            (r"%APPDATA%\LILITH\log.txt is full", "<path>"),
            (
                r"can't open 'D:\My Models\a b.safetensors' now",
                "can't open '<path>",
            ),
            // After a `:`, a `>` or a non-ASCII character.
            (r"Error:D:\Clients\Acme\x.txt", "Error:<path>"),
            (r"->D:\Clients\Acme\x.txt", "-><path>"),
            (r"«D:\Clients\Acme Ltd\x.txt»", "«<path>"),
            (r"Fehler:\\nas\Kunden\x.txt", "Fehler:<path>"),
            (r"Fehler—D:\Kunden\x.txt", "Fehler—<path>"),
            (
                "file:///D:/Clients/Acme/Main.qml:7:3: ReferenceError",
                "<path>:7:3: ReferenceError",
            ),
        ] {
            assert_eq!(cut(line), want, "{line}");
        }
    }

    /// A path runs to the next clear break (a tab, the line's end, or the `"`
    /// after a path that follows one), and only the text after that break stays. No quote or
    /// bracket a name may hold ends it, so the words after it go, a `, ` among them.
    #[test] // spec: QA-118, QA-109
    fn a_path_runs_to_the_next_clear_break() {
        let cut = |line: &str| without_paths(line, &Profile::default());
        for (line, want) in [
            (r"'D:\Clients\Sample Name\x.png' not found", "'<path>"),
            (
                r#"File "D:\x\main.py", line 12, in <module>"#,
                r#"File "<path>", line 12, in <module>"#,
            ),
            (
                r#"File "/srv/x/a.py", line 3, in "b""#,
                r#"File "<path>", line 3, in "b""#,
            ),
            (r"(see D:\x\Some Name\y.log) now", "(see <path>"),
            (r"(see D:\x\Some Name\y.log)", "(see <path>)"),
            ("D:\\x\\y.png\tdenied", "<path>\tdenied"),
            ("D:\\x\\Some Name\nnext line", "<path>\nnext line"),
            (r"cannot open C:\x\y.txt.", "cannot open <path>."),
            (r"error in D:\Work\x.py, line 3", "error in <path>"),
            (
                "Cannot open C:/a/b.png for reading and/or writing",
                "Cannot open <path>",
            ),
            (r"C:\Program Files (x86)\Qt\x.dll failed to load", "<path>"),
            (
                r"--output-directory=D:\models (\\nas\share\x)",
                "--output-directory=<path>",
            ),
        ] {
            assert_eq!(cut(line), want, "{line}");
        }
    }

    /// QA-109 ("paths left out", relative ones too): no name at a path's end survives, however
    /// it is written: with spaces, dots, capitals or none, an extension or none, a `, `, `; `
    /// or ` - ` in it, after a relative path or a drive glued to a word. One `<path>` stands
    /// for each.
    #[test] // spec: QA-109, QA-118
    fn no_name_at_a_path_s_end_survives() {
        let cut = |line: &str| without_paths(line, &profile());
        for (line, want) in [
            (
                r"cannot open D:\Clients\Sample.Folder Two",
                "cannot open <path>",
            ),
            (r"D:\Clients\x\Sample.Folder Two.png now", "<path>"),
            (
                r"Loading models\loras\Sample Name.safetensors now",
                "<path>",
            ),
            (r"ERRD:\Clients\Sample Name", "<path>"),
            (
                r"cannot open D:\Clients\sample folder name",
                "cannot open <path>",
            ),
            (r"cannot open D:\Clients\Sample x.png", "cannot open <path>"),
            (
                r"C:\Users\Fake\Fake User\notes\sample name draft.txt is locked",
                "<path>",
            ),
            (r"models\loras\sample name v2.safetensors failed", "<path>"),
            // A `, `, a `; ` and a ` - ` in a folder name.
            (r"cannot open D:\Clients\Sample, Name", "cannot open <path>"),
            (r"D:\Clients\Sample, Name Two\x.png failed", "<path>"),
            (r"D:\Clients\Sample; Name\x.png failed", "<path>"),
            (r"D:\Clients\Project - Sample Client\x.png failed", "<path>"),
            // An apostrophe in a name, quoted or not.
            (
                r"cannot open D:\Clients\Shop's Files\x.png",
                "cannot open <path>",
            ),
            (
                r"cannot open 'D:\Clients\Shop's Files\x.png' now",
                "cannot open '<path>",
            ),
            ("'people/Shop's Name.x'", "<path>"),
            (
                r"abcC:\Users\Fake\Fake User\Docs\Sample Name.pdf",
                "abc<path>",
            ),
            (r"Err1D:\Clients\Acme\x.txt", "Err1<path>"),
            (
                r"FileNotFoundError: [Errno 2] No such file or directory: 'models\\loras\\clients\\Sample Name\\v2.safetensors'",
                "FileNotFoundError: [Errno 2] No such file or directory: <path>",
            ),
            (
                r"lora_name: 'people/Sample Name.safetensors' not in ['a.safetensors', 'people\\sample.safetensors']",
                "lora_name: <path>",
            ),
            ("a relative qml/shell/x.qml, and/or 1 / 2", "<path>"),
            // A capital drive glued to capitals is no path start (`ERROR:\n`), but its word
            // holds a `\`.
            (r"ERROR:\nTraceback follows", "<path>"),
            // A word and `:/` is no address.
            (r"cwd:/Users/x/y.txt", "<path>"),
            (r"abcC:/x/Some Name/y", "<path>"),
            ("can't open models/x.bin, it's locked", "<path>"),
        ] {
            assert_eq!(cut(line), want, "{line}");
        }
    }

    /// Text with no separator, a `qrc:` address and a suite link that carries an id stay as
    /// they are; so does a web address with nothing after its host.
    #[test] // spec: QA-118
    fn addresses_stay() {
        for kept in [
            "qrc:/qt/qml/Lilith/UiKit/qml/shell/ShellWindow.qml:40:5: TypeError: x",
            "see qrc:/qt/qml/Lilith/a-b_c.qml and lil:task/t-1",
            "To see the GUI go to: http://127.0.0.1:8188/",
            "see https://doc.qt.io, or (https://doc.qt.io).",
            "The interface didn't answer for 6 s.",
            "%PATH% is long",
            "QFile::open: No file name specified",
            "a.safetensors isn't in 'the list'",
            "free space on C: is low",
        ] {
            assert_eq!(without_paths(kept, &profile()), kept);
        }
    }

    /// The suite's links keep `task/`, `confirm/` and `deny/` with their tokens;
    /// what follows a token goes on by the rule.
    #[test] // spec: QA-118
    fn suite_links_with_ids_stay() {
        for kept in [
            "see lil:task/t-0042 for it",
            "run lil:confirm/c-7 to go on",
            "or lil:deny/c-7 to stop",
            "or lil-dev:deny/cf_0123456789abcdef/0123abcd to stop",
            "or lil-dev:deny/cf_0123456789abcdef/<redacted> to stop",
            "see lil-test-a1:task/t-0042.",
        ] {
            assert_eq!(without_paths(kept, &profile()), kept);
        }
        let cut = |line: &str| without_paths(line, &profile());
        assert_eq!(cut(r"lil:task/x D:\Clients\Sample\y"), "lil:task/x <path>");
        assert_eq!(cut("lil:task/../open/D:/Clients/Sample"), "<path>");
    }

    /// Any other suite link becomes `lil:<link>`, an open link (an encoded path)
    /// and a workspace or project link among them, in every spelling.
    #[test] // spec: QA-118
    fn any_other_suite_link_goes() {
        for line in [
            "opened lil:open/QzpcVXNlcnM",
            "opened lil://open/QzpcVXNlcnM",
            "opened LIL:Open/QzpcVXNlcnM",
            "opened lil:open%2FQzpcVXNlcnM",
            "opened lil-dev:open/QzpcVXNlcnM",
            "opened lil://ffffffffffffffff/sample-project/img_0001",
            "opened lil://reveal/D:\\Clients\\Sample",
            "opened lil:sample",
        ] {
            assert_eq!(
                without_paths(line, &profile()),
                "opened lil:<link>",
                "{line}"
            );
        }
    }

    /// A Qt warning (`<location>:<line>[:<col>]: <message>`, as Qt 6.12's
    /// `QQmlError::toString` prints it) loses its whole location to one `<path>`, whatever its
    /// names hold; its line, column and message stay, and a path in the message goes by the
    /// rule. A `qrc:` location that holds only what a kept `qrc:` URL keeps stays. A line not
    /// in that shape goes by the rule alone.
    #[test] // spec: QA-118
    fn a_qt_warning_s_location_goes_whole() {
        let cut = |line: &str| without_paths(line, &profile());
        let message = "ReferenceError: foo is not defined";
        for location in [
            // A file URL, a plain path, and both under the profile (step 1 first).
            "file:///D:/Clients/Sample Name/Main.qml",
            r"C:\Clients\Sample Name\Main.qml",
            "file:///C:/Users/Fake/Fake User/Documents/Sketch/Main.qml",
            "file:///C:/Users/Fake/Fake%20User/Documents/Sketch/Main.qml",
            r"C:\Users\Fake\Fake User\Documents\Sketch\Main.qml",
            r"%USERPROFILE%\Documents\Main.qml",
            // Names that hold spaces, quotes, brackets and commas.
            "file:///D:/Clients/Sample, Name (1) 'SN' [x] {y}/Main.qml",
            r"D:\Clients\Sample, Name) 'SN\Main.qml",
            "file:///D:/Clients/Sample%20Name%2C%20'SN'/Main.qml",
            r"\\nas\share\Sample, Name (2)\Main.qml",
            // A POSIX location may hold `: `, so its line number is the last on the line.
            "file:///home/sample/Sample, Name: 'SN' (1)/Main.qml",
            "/home/sample/Sample Name/Main.qml",
            // A `qrc:` location with more than a kept `qrc:` URL keeps.
            "qrc:/a/Sample Name/Main.qml",
        ] {
            for mark in [":7: ", ":7:3: "] {
                let warning = format!("{location}{mark}{message}");
                assert_eq!(cut(&warning), format!("<path>{mark}{message}"), "{warning}");
            }
        }
        for (line, want) in [
            (
                "qrc:/qt/qml/Lilith/UiKit/qml/shell/ShellWindow.qml:40:5: TypeError: Cannot read property 'width' of null",
                "qrc:/qt/qml/Lilith/UiKit/qml/shell/ShellWindow.qml:40:5: TypeError: Cannot read property 'width' of null",
            ),
            // A path in the message goes too.
            (
                r"file:///D:/x/Main.qml:7: Error: cannot open D:\Clients\Sample Name\y.png",
                "<path>:7: Error: cannot open <path>",
            ),
            (
                r"qrc:/a/Main.qml:7:3: Cannot load models\Sample Name\x.png",
                "qrc:/a/Main.qml:7:3: <path>",
            ),
            (
                r"D:\a\b.qml:7: see Sample '90s\b.png 'x'",
                "<path>:7: <path>",
            ),
            // On each line, and with the line number last.
            (
                "first\nfile:///D:/Sample Name/Main.qml:12",
                "first\n<path>:12",
            ),
            // Not at the line's start, or no line number: the rule alone.
            ("see file:///home/x/a.qml:7: e", "see <path>"),
            ("file:///home/x/Sample: Name/a.qml", "<path>"),
            (
                "Main.qml:7: ReferenceError: x",
                "Main.qml:7: ReferenceError: x",
            ),
        ] {
            assert_eq!(cut(line), want, "{line}");
        }
    }

    /// Past its root, a Windows-shaped path ends at a character no Windows name
    /// may hold: `<>|?*"`, and a `:` that a digit, white space or the line's end follows. The
    /// colon of a drive or of `file:` and the `?` of `\\?\` are part of the root. An
    /// alternate data stream's name goes with the path. POSIX-shaped, relative and
    /// `file://host/` paths keep the cut.
    #[test] // spec: QA-118, QA-109
    fn a_windows_path_ends_where_its_names_cannot_go() {
        let cut = |line: &str| without_paths(line, &profile());
        for root in [
            r"C:\",
            "C:/",
            "/C:/",
            "file:/C:/",
            "file:///C:/",
            "file://localhost/C:/",
            r"\\?\C:\",
            r"\\?\UNC\nas\",
            r"\\nas\",
            r"%APPDATA%\",
            r"C:\Users\Fake\Fake User\",
            "file:///C:/Users/Fake/Fake User/",
        ] {
            let line = format!(r"open {root}Clients\Sample Name\x.png: denied");
            assert_eq!(cut(&line), "open <path>: denied", "{line}");
        }
        for (line, want) in [
            (
                r"open abcC:\Clients\Sample Name\x.png: denied",
                "open abc<path>: denied",
            ),
            (
                r"at C:\a\b.qml:7: see D:\Clients\Sample Name\x",
                "at <path>:7: see <path>",
            ),
            (
                r"see file:///D:/Clients/Sample Name/Main.qml:7:3: X",
                "see <path>:7:3: X",
            ),
            // An alternate data stream's name goes.
            (r"open D:\x\Sample Name.txt:Zone.Identifier", "open <path>"),
            (r"open D:\x\a.txt:Sample Name", "open <path>"),
            // Each character a name can't hold.
            (r"D:\x\Sample Name\*.png", "<path>*.png"),
            (r"D:\x\Sample Name\a|b", "<path>|b"),
            (r"D:\x\Sample Name<b", "<path><b"),
            (r"D:\x\Sample Name>b", "<path>>b"),
            (r#"D:\x\Sample Name"b"#, r#"<path>"b"#),
            (r"D:\x\Sample Name?b", "<path>?b"),
            (r"'D:\x\Sample Name.png': denied", "'<path>: denied"),
            // POSIX, relative and host paths keep the cut.
            (r"/home/x/Sample: Name/y.png failed", "<path>"),
            (r"models\loras\Sample: Name.safetensors", "<path>"),
            ("see file://nas/Sample: Name/x.png", "see <path>"),
        ] {
            assert_eq!(cut(line), want, "{line}");
        }
    }

    /// A path with no root has no known start, so its cut starts
    /// right after the last clear break before it: the line's start, a tab, `: ` or `"`. No
    /// quote or bracket a name may hold is a break, opened or closed, before the word or
    /// after it; and a separator right after a closing quote is no root.
    #[test] // spec: QA-118, QA-109
    fn a_path_with_no_root_is_cut_from_the_last_clear_break() {
        let cut = |line: &str| without_paths(line, &Profile::default());
        for (line, want) in [
            (
                r"lora_name: 'Sample Name\v2.safetensors' not found",
                "lora_name: <path>",
            ),
            (
                r#"File "Sample Name\x.py", line 3"#,
                r#"File "<path>", line 3"#,
            ),
            (r"Loading Sample Name\v2.safetensors now", "<path>"),
            (r"open C:Sample Name\x.png", "<path>"),
            (r"open C:Sample Name\x.png and C:Other\y", "<path>"),
            (r"Error: cannot load Sample Name\x.png", "Error: <path>"),
            (r"(see Sample Name\x.png) now", "<path>"),
            (r"No such file: 'Sample Name\x.png'", "No such file: <path>"),
            ("done\tSample Name\\x.png", "done\t<path>"),
            (
                r#"{"path": "Sample Name\\x.png", "n": 1}"#,
                r#"{"path": "<path>", "n": 1}"#,
            ),
            // A quote or bracket a name holds, closed later on the line or not.
            (r"Loading Sample '90s Photos\x.png from 'cache'", "<path>"),
            (r"Loading Sample (2019 Photos\x.png (cached)", "<path>"),
            (r"Loading Sample [2019 Photos\x.png [cached]", "<path>"),
            (r"Loading Sample 'Til Dawn\x.png from 'cache'", "<path>"),
            (r"a (1) Sample Name\x.png", "<path>"),
            (r"Sample 'SN' Name\x.png", "<path>"),
            (r"Samples' Name\x.png", "<path>"),
            (r"Loading (Sample Name)\x.png", "<path>"),
            // A quoted first folder and an unquoted rest.
            (r"Loading 'Sample Name'\x.png", "<path>"),
            (r"Loading 'Sample Name'/x.png done", "<path>"),
            // A lone `\` or `/` is a root only right after a clear
            // break, so a name that ends in a character a word may start after goes too.
            (r"Sample Name,\x.png", "<path>"),
            (r"Sample=\x.png", "<path>"),
            (r"Sample;\x.png", "<path>"),
            (r"Sample Name (\x.png", "<path>"),
            (r"Sample Name [\x.png", "<path>"),
            (r"Sample Name {\x.png", "<path>"),
            (r"x (Sample Name (\y.png", "<path>"),
            (r"<Sample Name>\x.png", "<path>"),
            (r"<Sample Name>/x.png", "<path>"),
            (r"Sample >\x.png", "<path>"),
            (r"Sample /x.png", "<path>"),
            (r"cannot open Sample Name /x.png", "<path>"),
            (r"Sample's \x.png", "<path>"),
            (r"'Sample Name' /x.png", "<path>"),
            // Right after a clear break, a lone separator is a root.
            ("cwd: /home/x/Sample Name", "cwd: <path>"),
            ("done\t/home/x/Sample Name", "done\t<path>"),
            // Words before a tab that comes before a path stay (the spec's own example).
            ("Sample Name:\t/x.png", "Sample Name:\t<path>"),
            (r#"open "/home/x/Sample Name" now"#, r#"open "<path>" now"#),
            ("/home/x/Sample Name", "<path>"),
            // `/C:/` is a root of its own, Windows-shaped.
            (
                r"open /C:/Clients\Sample\x.png: denied",
                "open <path>: denied",
            ),
            // A cut that reaches back to the one before it joins it.
            (r"see D:\x\*.png Sample Name\y.png", "see <path>"),
            // Never past an earlier cut.
            (
                r"see D:\x\y.qml:3: then Sample Name\x",
                "see <path>:3: <path>",
            ),
        ] {
            assert_eq!(cut(line), want, "{line}");
        }
    }

    /// `%5C` and `%2F`, in any case, are separators, outside a link and
    /// in a web address's path.
    #[test] // spec: QA-118, QA-109
    fn an_encoded_separator_is_a_separator() {
        let cut = |line: &str| without_paths(line, &Profile::default());
        for (line, want) in [
            (r"Loading D%3A%5CClients%5CSample%5Cx.png", "<path>"),
            (r"Loading Sample%20Name%2fx.png now", "<path>"),
            (
                "GET http://127.0.0.1:8188/api/userdata/workflows%2FSample%20Name.json 404",
                "GET http://127.0.0.1:8188/<path> 404",
            ),
            (
                "see http://h/view/D%3A%5CClients%5CSample",
                "see http://h/<path>",
            ),
        ] {
            assert_eq!(cut(line), want, "{line}");
        }
        assert!(has_separator("a%5cb") && has_separator("a%2Fb") && has_separator("a/b"));
        assert!(!has_separator("a%20b") && !has_separator("50%"));
    }

    /// A web address keeps its scheme and host (with port) only; its
    /// user info goes, and anything after its host becomes `/<path>`, up to white space or
    /// the line's end, whatever is glued to it; with a separator there, up to the next clear
    /// break. A `qrc:` URL keeps its plain run; what follows it goes on by the rule. Any other
    /// scheme is cut like a path.
    #[test] // spec: QA-118
    fn a_link_keeps_only_what_holds_no_name() {
        let cut = |line: &str| without_paths(line, &profile());
        for (line, want) in [
            // A path glued after a kept link.
            (r"https://h/x;D:\Clients\Sample\x.png", "https://h/<path>"),
            (r"https://h/x,D:\Clients\Sample\x.png", "https://h/<path>"),
            (r"https://h/x|D:\Clients\Sample\x.png", "https://h/<path>"),
            (r"https://h/p'D:\Clients\Sample\x'", "https://h/<path>"),
            (
                r"see https://h/x)D:\Clients\Sample\x",
                "see https://h/<path>",
            ),
            (
                r"url=https://h/x&p=D:\Clients\Sample\x.png",
                "url=https://h/<path>",
            ),
            ("https://h/x;/home/Sample/x.png", "https://h/<path>"),
            (r"qrc:/x/y.qml|D:\Clients\Sample\x", "qrc:/x/y.qml|<path>"),
            (r"qrc:/x/y.qml;D:\Clients\Sample\x", "qrc:/x/y.qml;<path>"),
            // User info.
            (
                "https://sample.name@github.com/acme/repo.git",
                "https://github.com/<path>",
            ),
            (
                "https://samplename:secret@github.com:8443/acme/repo.git",
                "https://github.com:8443/<path>",
            ),
            (
                "fatal: could not read Password for 'https://user@github.com': terminal prompts disabled",
                "fatal: could not read Password for 'https://github.com/<path> terminal prompts disabled",
            ),
            // A path, query or fragment, decoded or not.
            ("see https://h/Clients/Sample Name", "see https://h/<path>"),
            (
                "(see https://h/p?a=Sample Name) now",
                "(see https://h/<path>",
            ),
            ("see https://h?q=x now", "see https://h/<path> now"),
            // An `@` after white space and before any `/`, `?`, `#`
            // or the line's end may end user info with a raw space: cut to the line's end.
            ("https://Sample Name@h/x", "<path>"),
            ("see https://Sample Name@h/x now", "see <path>"),
            ("see https://h then Sample@x.example", "see <path>"),
            ("https://user@host/x", "https://host/<path>"),
            // White space before the first `/`, `?` or `#` after
            // `://`, with an `@` after it, cuts to the line's end; a valid address stays.
            ("https://Sample Name:p/ss@h/x", "<path>"),
            ("https://Sample Name:p?ss@h/x", "<path>"),
            ("https://Sample Name:p#ss@h/x", "<path>"),
            ("see https://Sample Name:p/ss@h/x now", "see <path>"),
            // An `@` after the first `/`, `?` or `#`, with no white space before it: user
            // info that holds a raw `/` is cut from the scheme, up to the next clear break.
            ("https://Sample%20Name:p/ss@h/x", "<path>"),
            ("https://Sample%20Name:p?ss@h/x", "<path>"),
            ("see https://Sample%20Name:p/ss@h/x\tnow", "see <path>\tnow"),
            (
                "GET https://Sample:p/ss@h/x 404 Not Found",
                "GET <path> 404 Not Found",
            ),
            // An `@` on the next line is no part of the address: the first word after `://`
            // is its host (a documented case of a valid address followed by text).
            (
                "https://Sample Name:p/ss\n@h/x",
                "https://Sample <path>\n<path>",
            ),
            (
                "see https://user:pw@h:8188/x?q#f",
                "see https://h:8188/<path>",
            ),
            ("see https://h now", "see https://h now"),
            (
                "see https://h:8188, then more",
                "see https://h:8188, then more",
            ),
            (
                "see https://h, or (https://h/x).",
                "see https://h, or (https://h/<path>).",
            ),
            // Of a cut's text, only an HTTP status and its reason stay.
            (
                "GET http://127.0.0.1:8188/api/prompt 404 Not Found",
                "GET http://127.0.0.1:8188/<path> 404 Not Found",
            ),
            (
                "Error transferring http://127.0.0.1:8188/view?filename=a.png - server replied: Not Found",
                "Error transferring http://127.0.0.1:8188/<path> server replied: Not Found",
            ),
            (
                "see https://h/Clients/Sample Name 500",
                "see https://h/<path> 500",
            ),
            (
                "see https://h/Clients/Sample 4044 Name",
                "see https://h/<path>",
            ),
            (
                "see https://h/Clients/Sample Name Found",
                "see https://h/<path>",
            ),
            (
                "see https://h/Clients/Sämple Nämé Ünïcode 404",
                "see https://h/<path> 404",
            ),
            (
                r"see http://host/p#C:\x\Sample Name",
                "see http://host/<path>",
            ),
            (
                "see https://doc.qt.io/qt-6/qml.html and lil:task/t-1",
                "see https://doc.qt.io/<path>",
            ),
            // Other schemes.
            ("smb://nas/Clients/Sample Name/x.png failed", "<path>"),
            ("got ftp://user@nas/Sample Name/x", "got <path>"),
            ("got sftp://nas/Sample Name/x", "got <path>"),
            ("got nfs://nas/Sample Name/x", "got <path>"),
            ("got webdav://nas/Sample Name/x", "got <path>"),
            ("got xyz://nas/Sample Name/x", "got <path>"),
            ("got file://nas/Sample Name/x", "got <path>"),
            ("got xfile:///C:/Sample Name/x", "got <path>"),
        ] {
            assert_eq!(cut(line), want, "{line}");
        }
    }

    /// The accepted residues (module docs), exactly as the module docs list them: each leaves
    /// a name's words because the name holds a clear break.
    #[test] // spec: QA-118, QA-109
    fn the_three_residues_are_what_the_docs_say() {
        let cut = |line: &str| without_paths(line, &Profile::default());
        for (line, want) in [
            (r"D:\Clients\x.txt:2024 Sample", "<path>:2024 Sample"),
            (r"Sample: Name\x.png", "Sample: <path>"),
            (
                r#""/home/x/Sample "SN" Name" denied"#,
                r#""<path> "SN" Name" denied"#,
            ),
            (r#"Sample "SN" Name\x.png"#, r#"Sample "SN" <path>"#),
        ] {
            assert_eq!(cut(line), want, "{line}");
        }
    }

    /// A path's last part is kept only as a file name with an extension on the
    /// one list; a folder, a path that ends in a separator, and any other name are not.
    #[test] // spec: QA-110, QA-113
    fn only_a_listed_file_name_is_a_kept_last_part() {
        for (path, want) in [
            (
                r"D:\models\loras\sample.safetensors",
                Some("sample.safetensors"),
            ),
            (r"C:\Program Files\x\comfy.EXE", Some("comfy.EXE")),
            ("qml/shell/Main.qml", Some("Main.qml")),
            ("suite.toml", Some("suite.toml")),
            (r"D:\Clients\Sample", None),
            (r"E:\Sample", None),
            (r"D:\Clients\Sample\", None),
            (r"D:\Clients\a.json\", None),
            (r"not found at D:\Clients\Sample", None),
            (r"D:\x\notes.txt", None),
            (r"D:\x\.json", None),
            (r"D:\x\Sample.json failed", None),
            ("D:/x/Sample%2Fa.json", None),
        ] {
            assert_eq!(kept_file_name(path), want, "{path}");
        }
    }
}
