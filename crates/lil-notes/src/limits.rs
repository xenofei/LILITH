//! The small-run limits (QA-095; P4e-R7; Appendix K, "Small-run limits"): fixed constants, and
//! the check of a run's `git diff --numstat` against them.

use std::fmt;
use std::time::Duration;

/// At most this many changed files outside tests.
pub const SMALL_MAX_FILES: usize = 3;

/// At most this many changed lines (added and deleted) outside tests.
pub const SMALL_MAX_CHANGED_LINES: u64 = 80;

/// At most this many changed test files, under `apps/**/tests/`.
pub const SMALL_MAX_TEST_FILES: usize = 6;

/// At most this many changed lines (added and deleted) in test files, under `apps/**/tests/`.
pub const SMALL_MAX_TEST_CHANGED_LINES: u64 = 600;

/// The largest change the Point and note panel shows, in bytes of its text as shown
/// ([`crate::change_view`]): the owner reads a change whole or not at all, so a run whose change
/// is larger escalates.
pub const CHANGE_VIEW_MAX: usize = 256 * 1024;

/// A run's time limit.
pub const RUN_LIMIT: Duration = Duration::from_secs(30 * 60);

/// How long a `waiting_quota` note waits when the CLI printed no reset time.
pub const QUOTA_RETRY: Duration = Duration::from_secs(15 * 60);

/// The paths a small run may never change, whatever the size of the change: `.github/` and
/// `.claude/` (P4e-R7), and every protected path of `dev/protected-paths.txt` (QA-019), written
/// as that file writes them. A pattern with a `/` is read from the repository's root, one
/// without from any folder; each also covers everything under it. Case is ignored.
pub const PROTECTED_PATHS: &[&str] = &[
    ".github/**",
    ".claude/**",
    "crates/lil-spec-tests/**",
    "**/proptest-regressions/**",
    "test-params.toml",
    "tools/git-hooks/**",
    "crates/lil-cli/src/dev/**",
    "crates/lil-dev-guard/**",
    "crates/lil-platform/src/hello.rs",
    "dev/protected-paths.txt",
    "dev/merge-guard.toml",
    "dev/diagnostics-allow.toml",
    ".github/workflows/ci-guard.yml",
    ".github/workflows/post-merge.yml",
    ".github/workflows/**",
    ".config/nextest.toml",
    ".cargo/**",
    "/Cargo.toml",
    "crates/lil-cli/Cargo.toml",
    "crates/lil-cli/build.rs",
    "crates/lil-cli/src/main.rs",
    "rust-toolchain.toml",
    ".gitattributes",
];

/// One file of `git diff --numstat`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStat {
    /// Repo-relative, with `/`.
    pub path: String,
    /// Lines added; `None` for a binary file.
    pub added: Option<u64>,
    /// Lines deleted; `None` for a binary file.
    pub deleted: Option<u64>,
}

/// A run's change, file by file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiffStat {
    pub files: Vec<FileStat>,
}

impl DiffStat {
    /// `git diff --numstat -z --no-renames` output: `added\tdeleted\tpath\0` per file, `-` for
    /// the counts of a binary file.
    pub fn parse_numstat_z(text: &str) -> DiffStat {
        let files = text
            .split('\0')
            .filter(|entry| !entry.is_empty())
            .filter_map(|entry| {
                let mut parts = entry.splitn(3, '\t');
                let added = parts.next()?.trim_start_matches('\n');
                let deleted = parts.next()?;
                let path = parts.next()?;
                Some(FileStat {
                    path: path.replace('\\', "/"),
                    added: added.parse().ok(),
                    deleted: deleted.parse().ok(),
                })
            })
            .collect();
        DiffStat { files }
    }

    /// The files that count against the limits: every one but the tests under `apps/`.
    pub fn counted(&self) -> impl Iterator<Item = &FileStat> {
        self.files.iter().filter(|f| !is_app_test(&f.path))
    }

    /// The changed lines of the counted files; [`check_small`] escalates a file without counts
    /// before these are summed.
    pub fn counted_lines(&self) -> u64 {
        self.counted().map(FileStat::lines).sum()
    }

    /// The test files under `apps/`, which have limits of their own.
    pub fn tests(&self) -> impl Iterator<Item = &FileStat> {
        self.files.iter().filter(|f| is_app_test(&f.path))
    }
}

impl FileStat {
    /// Its changed lines, added and deleted.
    fn lines(&self) -> u64 {
        self.added.unwrap_or(0) + self.deleted.unwrap_or(0)
    }
}

/// Why a run escalates: it would exceed a limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Escalate {
    /// A changed path's name isn't [`is_safe_path`]: it could carry more than a file name into a
    /// build step (a `;` splits a CMake list).
    UnsafeName(String),
    /// It changes a protected path, `.github/` and `.claude/` among them.
    Protected(String),
    /// It changes a file other than a `.qml` or `.js` file under `apps/`, tests included.
    Outside(String),
    /// Git can't count its lines (`-` in the numstat: a binary file, or `-diff`), so it can't
    /// be measured against the limits.
    Unmeasured(String),
    /// It changes more than [`SMALL_MAX_FILES`] files outside tests.
    TooManyFiles(usize),
    /// It changes more than [`SMALL_MAX_CHANGED_LINES`] lines outside tests.
    TooManyLines(u64),
    /// It changes more than [`SMALL_MAX_TEST_FILES`] test files.
    TooManyTestFiles(usize),
    /// It changes more than [`SMALL_MAX_TEST_CHANGED_LINES`] lines in test files.
    TooManyTestLines(u64),
    /// Its diff, as the Point and note panel shows it, is this many bytes, more than
    /// [`CHANGE_VIEW_MAX`].
    TooLargeToRead(usize),
}

impl fmt::Display for Escalate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Escalate::UnsafeName(path) => write!(
                f,
                "the change touches {path}, a name a small run can't take: letters, digits, _, ., \
                 / and - only, starting with a letter, digit or _, and no .. segment"
            ),
            Escalate::Protected(path) => write!(
                f,
                "the change touches {path}, a protected path, so it goes to the orchestrator"
            ),
            Escalate::Outside(path) => write!(
                f,
                "the change touches {path}; a small run changes only .qml and .js files under apps/"
            ),
            Escalate::Unmeasured(path) => write!(
                f,
                "git can't count the changed lines of {path} (binary, or -diff), so it can't be \
                 measured against the small-run limits"
            ),
            Escalate::TooManyFiles(n) => write!(
                f,
                "the change touches {n} files; a small run changes at most {SMALL_MAX_FILES}"
            ),
            Escalate::TooManyLines(n) => write!(
                f,
                "the change has {n} changed lines; a small run changes at most \
                 {SMALL_MAX_CHANGED_LINES}"
            ),
            Escalate::TooManyTestFiles(n) => write!(
                f,
                "the change touches {n} test files; a small run changes at most \
                 {SMALL_MAX_TEST_FILES}"
            ),
            Escalate::TooManyTestLines(n) => write!(
                f,
                "the change has {n} changed lines in test files; a small run changes at most \
                 {SMALL_MAX_TEST_CHANGED_LINES}"
            ),
            Escalate::TooLargeToRead(bytes) => write!(
                f,
                "the change is too large to read in the panel: {} KiB as shown, and the panel \
                 shows a change only whole, at most {} KiB",
                bytes.div_ceil(1024),
                CHANGE_VIEW_MAX / 1024
            ),
        }
    }
}

/// Whether `diff` stays within the small-run limits (P4e-R7). A protected path escalates first,
/// whatever the size; then a path whose name isn't [`is_safe_path`] (with `--no-renames`, both
/// sides of a rename are paths of the diff); then any file outside the allowed paths; then any
/// file whose lines git can't count, tests included; then the counts, outside tests and then of
/// the tests.
pub fn check_small(diff: &DiffStat) -> Result<(), Escalate> {
    if let Some(f) = diff.files.iter().find(|f| is_protected(&f.path)) {
        return Err(Escalate::Protected(f.path.clone()));
    }
    if let Some(f) = diff.files.iter().find(|f| !is_safe_path(&f.path)) {
        return Err(Escalate::UnsafeName(f.path.clone()));
    }
    if let Some(f) = diff.files.iter().find(|f| !is_app_source(&f.path)) {
        return Err(Escalate::Outside(f.path.clone()));
    }
    if let Some(f) = diff
        .files
        .iter()
        .find(|f| f.added.is_none() || f.deleted.is_none())
    {
        return Err(Escalate::Unmeasured(f.path.clone()));
    }
    let files = diff.counted().count();
    if files > SMALL_MAX_FILES {
        return Err(Escalate::TooManyFiles(files));
    }
    let lines = diff.counted_lines();
    if lines > SMALL_MAX_CHANGED_LINES {
        return Err(Escalate::TooManyLines(lines));
    }
    let tests = diff.tests().count();
    if tests > SMALL_MAX_TEST_FILES {
        return Err(Escalate::TooManyTestFiles(tests));
    }
    let lines: u64 = diff.tests().map(FileStat::lines).sum();
    if lines > SMALL_MAX_TEST_CHANGED_LINES {
        return Err(Escalate::TooManyTestLines(lines));
    }
    Ok(())
}

/// Whether the repo-relative `path` is a name a small run may change: it matches
/// `^[A-Za-z0-9_][A-Za-z0-9_./-]*$` and has no `..` segment.
pub fn is_safe_path(path: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut bytes = path.bytes();
    bytes.next().is_some_and(plain)
        && bytes.all(|b| plain(b) || b"./-".contains(&b))
        && !path.split('/').any(|segment| segment == "..")
}

/// Whether the repo-relative `path` is under one of [`PROTECTED_PATHS`].
pub fn is_protected(path: &str) -> bool {
    let path = path.replace('\\', "/").to_ascii_lowercase();
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    PROTECTED_PATHS.iter().any(|pattern| {
        let pattern = pattern.to_ascii_lowercase();
        let anchored = pattern.starts_with('/') || pattern.trim_end_matches('/').contains('/');
        let body = pattern.trim_start_matches('/').trim_end_matches('/');
        let base = if anchored {
            body.to_string()
        } else {
            format!("**/{body}")
        };
        let mut globs = vec![base.clone()];
        if !base.ends_with("**") {
            globs.push(format!("{base}/**"));
        }
        globs.iter().any(|glob| {
            let parts: Vec<&str> = glob.split('/').collect();
            glob_segments(&parts, &segments)
        })
    })
}

/// `apps/**/*.qml` or `apps/**/*.js`, tests under `apps/**/tests/` included.
fn is_app_source(path: &str) -> bool {
    path.starts_with("apps/") && (path.ends_with(".qml") || path.ends_with(".js"))
}

/// A file under `apps/**/tests/`.
fn is_app_test(path: &str) -> bool {
    let mut segments = path.split('/');
    segments.next() == Some("apps") && {
        let rest: Vec<&str> = segments.collect();
        rest.len() >= 2 && rest[..rest.len() - 1].contains(&"tests")
    }
}

/// Whether the glob's segments match the path's: `**` is any number of segments, and `*` in a
/// segment any run of characters but `/`.
fn glob_segments(glob: &[&str], path: &[&str]) -> bool {
    match glob.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|skip| glob_segments(rest, &path[skip..])),
        Some((first, rest)) => path
            .split_first()
            .is_some_and(|(seg, tail)| glob_segment(first, seg) && glob_segments(rest, tail)),
    }
}

fn glob_segment(glob: &str, seg: &str) -> bool {
    match glob.split_once('*') {
        None => glob == seg,
        Some((head, tail)) => {
            seg.starts_with(head)
                && (head.len()..=seg.len())
                    .filter(|&at| seg.is_char_boundary(at))
                    .any(|at| glob_segment(tail, &seg[at..]))
        }
    }
}
