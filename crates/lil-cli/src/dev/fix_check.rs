//! `lil dev fix-check --range <base>..<head>`: every bug fix carries a regression test and a
//! detector, or a reason there is none (plan DF, PDF-R2). `lil dev merge` and
//! `lil dev merge-flow` run [`check`] on the PR's range (`origin/main..<PR head>`) before they
//! merge, and CI runs the command on every PR.
//!
//! **A bug-fix commit** ([`is_bug_fix`]) is one whose subject's first word (split at
//! whitespace), in any letter case, is `fix`, `fixes` or `fixed`, or whose subject begins, in any
//! letter case, with `fix:` or `fix(<scope>):` (a non-empty scope); or whose message has the
//! line `Fixes: F-<6 lowercase hex digits>`. `Fixture ...` is not a fix. Merge commits (more
//! than one parent) are skipped.
//!
//! **Trailer lines** ([`message_trailers`]): the four keys `Fixes`, `Regression-test`,
//! `Detector` and `No-detector` are read from every line of the commit message's body shaped
//! `<Key>: <value>` (the key at the line's start, in any letter case), wherever it stands, not
//! only from git's trailer block (the last paragraph): agents' commits end with a
//! `Co-Authored-By` paragraph, and a `Fixes:` line followed by prose still marks a fix.
//!
//! **What a bug fix needs:**
//!
//! - at least one line `Regression-test: <test name>`, and each one names a test this range
//!   adds or changes ([`names_a_changed_test`]): the name (its last `::` segment, for a Rust test
//!   path) appears, not as part of a longer word, on an added line of `git diff -M
//!   <base>...<head>` (renames detected, so a moved file's unchanged lines aren't added) in a
//!   test file. A test file is one with a `tests` directory in its path, a file named
//!   `tests.rs` (a `#[cfg(test)] mod tests;` module file), a `tst_*.qml`, or a file other than
//!   `.rs` whose name before its last dot ends in `_test` or starts with `test_`
//!   ([`is_test_path`]; `src/test_app.rs` and the like are production code); in any other `.rs`
//!   file, an added line after the `#[cfg(test)]` that opens a `mod ... {` counts
//!   ([`cfg_test_start`]: clippy keeps the test module last);
//! - at least one line `Detector: <id>` or `No-detector: <reason>`; each detector id is one of
//!   [`DETECTORS`], and each reason is non-empty.
//!
//! Every git command the check runs has `GIT_OPTIONAL_LOCKS=0` and `--no-optional-locks`: a
//! check never takes a git lock (plan DF's Global Constraints).

use super::guard::escape_controls;
use anyhow::{Context, Result, bail};
use lil_protocol::diagnostics_ids::DETECTORS;
use std::path::Path;
use std::process::Command;

/// One commit of the range, as git reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub sha: String,
    /// How many parents it has: a merge commit has more than one.
    pub parents: usize,
    pub subject: String,
    /// The message's trailer lines of the four keys ([`message_trailers`]), `(key, value)`.
    pub trailers: Vec<(String, String)>,
}

/// A bug-fix commit that lacks something, and what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub sha: String,
    pub subject: String,
    /// One plain phrase per thing it lacks.
    pub lacks: Vec<String>,
}

impl Failure {
    /// `<short sha> <subject>: <what it lacks>; <...>`, control characters escaped.
    pub fn line(&self) -> String {
        format!(
            "{} {}: {}",
            self.sha.get(..7).unwrap_or(&self.sha),
            escape_controls(&self.subject),
            escape_controls(&self.lacks.join("; "))
        )
    }
}

/// Whether a commit with this subject and these trailers is a bug fix (see the module doc).
pub fn is_bug_fix(subject: &str, trailers: &[(String, String)]) -> bool {
    let lower = subject.trim_start().to_ascii_lowercase();
    let first = lower.split_whitespace().next().unwrap_or("");
    let conventional = lower.starts_with("fix:")
        || lower
            .strip_prefix("fix(")
            .and_then(|rest| rest.split_once("):"))
            .is_some_and(|(scope, _)| !scope.is_empty() && !scope.contains(')'));
    matches!(first, "fix" | "fixes" | "fixed")
        || conventional
        || values(trailers, "Fixes").any(is_finding_id)
}

/// `F-` and 6 lowercase hex digits (QA-113).
fn is_finding_id(v: &str) -> bool {
    v.strip_prefix("F-")
        .is_some_and(|h| h.len() == 6 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// The keys read from a commit message ([`message_trailers`]).
const KEYS: [&str; 4] = ["Fixes", "Regression-test", "Detector", "No-detector"];

/// Every line of `body` shaped `<Key>: <value>` for one of [`KEYS`] (the key at the line's
/// start, in any letter case), anywhere in it: `(key as in KEYS, value trimmed)`.
pub fn message_trailers(body: &str) -> Vec<(String, String)> {
    body.lines()
        .filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            let key = KEYS.iter().find(|k| k.eq_ignore_ascii_case(key))?;
            Some((key.to_string(), value.trim().to_string()))
        })
        .collect()
}

/// The values of the trailers named `key` (in any letter case).
fn values<'t>(trailers: &'t [(String, String)], key: &'t str) -> impl Iterator<Item = &'t str> {
    trailers
        .iter()
        .filter(move |(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_str())
}

/// Whether `path` (repo-relative, `/`-separated) is a test file (see the module doc).
pub fn is_test_path(path: &str) -> bool {
    let mut parts: Vec<&str> = path.split('/').collect();
    let name = parts.pop().unwrap_or("");
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    parts.contains(&"tests")
        || name == "tests.rs"
        || (name.starts_with("tst_") && ext == "qml")
        || (ext != "rs" && (stem.ends_with("_test") || stem.starts_with("test_")))
}

/// The 1-based line of the `#[cfg(test)]` that opens a test module (`mod <name> {`, after any
/// other attributes, comments or blank lines, with any visibility), in a Rust file's text.
pub fn cfg_test_start(text: &str) -> Option<usize> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    lines.iter().enumerate().find_map(|(i, line)| {
        if *line != "#[cfg(test)]" {
            return None;
        }
        let item = lines[i + 1..]
            .iter()
            .find(|l| !l.is_empty() && !l.starts_with("#[") && !l.starts_with("//"))?;
        let item = match item.strip_prefix("pub") {
            Some(rest) if rest.starts_with('(') => rest.split_once(')').map_or(rest, |(_, r)| r),
            Some(rest) => rest,
            None => item,
        };
        (item.trim_start().starts_with("mod ") && item.ends_with('{')).then_some(i + 1)
    })
}

/// One file's added lines in a diff: `(line number in the new file, text)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedFile {
    pub path: String,
    pub lines: Vec<(usize, String)>,
}

/// The added lines of a `git diff --unified=0 --src-prefix=a/ --dst-prefix=b/`, by file.
pub fn added_lines(diff: &str) -> Vec<AddedFile> {
    let mut files: Vec<AddedFile> = Vec::new();
    // The current file (`None` for a deletion) and the next new-file line number.
    let mut current: Option<AddedFile> = None;
    let mut next = 0;
    let mut in_hunk = false;
    let flush = |f: Option<AddedFile>, files: &mut Vec<AddedFile>| {
        if let Some(f) = f.filter(|f| !f.lines.is_empty()) {
            files.push(f);
        }
    };
    for line in diff.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.starts_with("diff --git ") {
            flush(current.take(), &mut files);
            in_hunk = false;
        } else if !in_hunk && let Some(target) = line.strip_prefix("+++ ") {
            let target = target.trim_end_matches('\t').trim_matches('"');
            current = target.strip_prefix("b/").map(|path| AddedFile {
                path: path.to_string(),
                lines: Vec::new(),
            });
        } else if let Some(header) = line.strip_prefix("@@ ") {
            // `@@ -a[,b] +c[,d] @@`: added lines are numbered from c.
            next = header
                .split_whitespace()
                .find_map(|w| w.strip_prefix('+'))
                .and_then(|w| w.split(',').next())
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
            in_hunk = true;
        } else if in_hunk && let Some(text) = line.strip_prefix('+') {
            if let Some(f) = current.as_mut() {
                f.lines.push((next, text.to_string()));
            }
            next += 1;
        } else if in_hunk && line.starts_with(' ') {
            next += 1;
        }
    }
    flush(current.take(), &mut files);
    files
}

/// Whether `name` appears in `line`, not as part of a longer word.
fn has_name(line: &str, name: &str) -> bool {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    line.match_indices(name).any(|(at, _)| {
        !word(line[..at].chars().next_back()) && !word(line[at + name.len()..].chars().next())
    })
}

/// Whether `name` (its last `::` segment) appears on an added test line of `files`. `text_at_head`
/// gives a file's text at the range's head, asked only for a `.rs` file outside the test paths
/// where the name appears.
pub fn names_a_changed_test(
    name: &str,
    files: &[AddedFile],
    text_at_head: &mut dyn FnMut(&str) -> Result<String>,
) -> Result<bool> {
    let name = name.rsplit("::").next().unwrap_or("").trim();
    if name.is_empty() {
        return Ok(false);
    }
    for f in files {
        let mut hits = f
            .lines
            .iter()
            .filter(|(_, text)| has_name(text, name))
            .map(|(n, _)| *n)
            .peekable();
        if hits.peek().is_none() {
            continue;
        }
        if is_test_path(&f.path) {
            return Ok(true);
        }
        if f.path.ends_with(".rs")
            && let Some(start) = cfg_test_start(&text_at_head(&f.path)?)
            && hits.any(|n| n > start)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The bug-fix commits of `commits` that lack something. `names_test` says whether a
/// `Regression-test` value names a test the range adds or changes.
pub fn judge(
    commits: &[Commit],
    names_test: &mut dyn FnMut(&str) -> Result<bool>,
) -> Result<Vec<Failure>> {
    let mut failures = Vec::new();
    for c in commits {
        if c.parents > 1 || !is_bug_fix(&c.subject, &c.trailers) {
            continue;
        }
        let mut lacks = Vec::new();
        let tests: Vec<&str> = values(&c.trailers, "Regression-test").collect();
        if tests.is_empty() {
            lacks.push("no line `Regression-test: <test name>`".to_string());
        }
        for t in tests {
            if !names_test(t)? {
                lacks.push(format!(
                    "`Regression-test: {t}` names no test this range adds or changes"
                ));
            }
        }
        let detectors: Vec<&str> = values(&c.trailers, "Detector").collect();
        let reasons: Vec<&str> = values(&c.trailers, "No-detector").collect();
        if detectors.is_empty() && reasons.is_empty() {
            lacks.push("no line `Detector: <id>` or `No-detector: <reason>`".to_string());
        }
        for d in detectors {
            if !DETECTORS.contains(&d) {
                lacks.push(format!(
                    "`Detector: {d}` is not a known detector ({})",
                    DETECTORS.join(", ")
                ));
            }
        }
        if reasons.iter().any(|r| r.is_empty()) {
            lacks.push("`No-detector:` gives no reason".to_string());
        }
        if !lacks.is_empty() {
            failures.push(Failure {
                sha: c.sha.clone(),
                subject: c.subject.clone(),
                lacks,
            });
        }
    }
    Ok(failures)
}

/// `git` in `repo`, without optional locks.
fn git_command(repo: &Path, args: &[&str]) -> Command {
    let mut cmd = super::root::git_command();
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .arg("--no-optional-locks")
        .arg("-C")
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
        let what = args.first().copied().unwrap_or("");
        let err = String::from_utf8_lossy(&out.stderr);
        match err.trim() {
            "" => bail!("git {what} failed"),
            err => bail!("git {what} failed: {err}"),
        }
    }
    Ok(out.stdout)
}

/// `<base>..<head>` into its two sides; `a...b` and empty sides are refused.
pub fn parse_range(spec: &str) -> Result<(&str, &str)> {
    match spec.split_once("..") {
        Some((base, head)) if !spec.contains("...") && !base.is_empty() && !head.is_empty() => {
            Ok((base, head))
        }
        _ => bail!(
            "`{}`: give a range as <base>..<head>",
            escape_controls(spec)
        ),
    }
}

/// `rev` pinned to its commit's SHA. A revision starting with `-` is refused.
fn resolve(repo: &Path, rev: &str) -> Result<String> {
    if rev.is_empty() || rev.starts_with('-') {
        bail!("invalid revision `{}`", escape_controls(rev));
    }
    let out = git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{rev}^{{commit}}"),
        ],
    )
    .with_context(|| format!("unknown revision `{}`", escape_controls(rev)))?;
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

/// The commits reachable from `head` and not from `base` (both SHAs), newest first.
fn commits(repo: &Path, base: &str, head: &str) -> Result<Vec<Commit>> {
    let out = git(
        repo,
        &[
            "log",
            "--no-color",
            "--no-show-signature",
            "--no-notes",
            "--encoding=UTF-8",
            "-z",
            "--format=%H%x1f%P%x1f%s%x1f%b",
            head,
            &format!("^{base}"),
            "--",
        ],
    )?;
    String::from_utf8_lossy(&out)
        .split('\0')
        .filter(|r| !r.trim().is_empty())
        .map(|record| {
            let mut parts = record.trim_start_matches('\n').splitn(4, '\x1f');
            let (Some(sha), Some(parents), Some(subject), Some(body)) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                bail!("git log: unexpected record `{}`", escape_controls(record));
            };
            Ok(Commit {
                sha: sha.to_string(),
                parents: parents.split_whitespace().count(),
                subject: subject.to_string(),
                trailers: message_trailers(body),
            })
        })
        .collect()
}

/// The failing bug-fix commits of `base..head` in `repo`. The regression tests are looked for in
/// `git diff <base>...<head>` (from the merge base), read only when the range has a bug fix.
pub fn check(repo: &Path, base: &str, head: &str) -> Result<Vec<Failure>> {
    let base = resolve(repo, base)?;
    let head = resolve(repo, head)?;
    let commits = commits(repo, &base, &head)?;
    let mut diff: Option<Vec<AddedFile>> = None;
    judge(&commits, &mut |name| {
        if diff.is_none() {
            let out = git(
                repo,
                &[
                    "diff",
                    "--no-color",
                    "--no-ext-diff",
                    "--no-textconv",
                    "-M",
                    "--unified=0",
                    "--src-prefix=a/",
                    "--dst-prefix=b/",
                    &format!("{base}...{head}"),
                    "--",
                ],
            )?;
            diff = Some(added_lines(&String::from_utf8_lossy(&out)));
        }
        let files = diff.as_deref().unwrap_or_default();
        names_a_changed_test(name, files, &mut |path| {
            let out = git(repo, &["cat-file", "blob", &format!("{head}:{path}")])?;
            Ok(String::from_utf8_lossy(&out).into_owned())
        })
    })
}

/// What a bug fix needs, said after the failing commits.
pub const NEEDS: &str = "A bug fix (a subject starting with fix, fixes or fixed, fix: or fix(<scope>):, or a line `Fixes: F-<id>` in its message) has in its commit message a line `Regression-test: <test name>`, naming a test this range adds or changes, and a line `Detector: <id>` or `No-detector: <reason>`. Amend or reword those commits to add them.";

/// `lil dev fix-check --range <base>..<head>`: exit 0 when every bug fix carries what it needs,
/// 1 listing each one that doesn't, and 2 when the check couldn't run.
pub fn run(range: &str) -> i32 {
    let checked = super::root::repo_root()
        .map_err(anyhow::Error::msg)
        .and_then(|repo| {
            let (base, head) = parse_range(range)?;
            check(&repo, base, head)
        });
    match checked {
        Err(e) => {
            eprintln!(
                "lil dev fix-check: couldn't check, so nothing is passed: {}",
                super::merge::one_line(&format!("{e:#}"))
            );
            2
        }
        Ok(found) if found.is_empty() => {
            println!(
                "Bug-fix check (QA-122): every bug fix in {} carries its regression test and detector.",
                escape_controls(range)
            );
            0
        }
        Ok(found) => {
            for f in &found {
                println!("{}", f.line());
            }
            println!(
                "Bug-fix check (QA-122): {} bug-fix commit(s) in {} lack what they need. {NEEDS}",
                found.len(),
                escape_controls(range)
            );
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trailers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn commit(sha: &str, subject: &str, t: &[(&str, &str)]) -> Commit {
        Commit {
            sha: sha.into(),
            parents: 1,
            subject: subject.into(),
            trailers: trailers(t),
        }
    }

    #[test]
    fn bug_fix_subjects_and_the_fixes_trailer() {
        for s in [
            "Fix the queue stall",
            "fixes a crash",
            "FIXED the log cap",
            "fix: the queue stall",
            "Fix(core): the queue stall",
            "fix(lil-cli): x",
        ] {
            assert!(is_bug_fix(s, &[]), "{s}");
        }
        for s in [
            "Fixture for the queue",
            "Prefix the names",
            "Add a fix for x",
            "fixup! x",
            "fix(): x",
            "Revert \"Fix the stall\"",
            "",
        ] {
            assert!(!is_bug_fix(s, &[]), "{s}");
        }
        let add = "Add the queue";
        assert!(is_bug_fix(add, &trailers(&[("Fixes", "F-0a1b2c")])));
        assert!(is_bug_fix(add, &trailers(&[("fixes", "F-0a1b2c")])));
        for v in ["F-0A1B2C", "F-0a1b2", "F-0a1b2c3", "#12", "F-0a1b2g", ""] {
            assert!(!is_bug_fix(add, &trailers(&[("Fixes", v)])), "{v}");
        }
        assert!(!is_bug_fix(add, &trailers(&[("Refs", "F-0a1b2c")])));
    }

    /// Controller ruling: the four keys are read from trailer-shaped lines anywhere in the body,
    /// not only git's last-paragraph trailer block.
    #[test]
    fn trailer_lines_are_read_anywhere_in_the_body() {
        let body = "The stall came back.\n\nRegression-test: stall_is_caught\ndetector: job_held\n\nCo-Authored-By: Someone <x@test.invalid>\n";
        assert_eq!(
            message_trailers(body),
            trailers(&[
                ("Regression-test", "stall_is_caught"),
                ("Detector", "job_held")
            ])
        );
        let prose =
            "Fixes: F-0a1b2c\nThe queue held a job after a resume, so it now\nreleases it.\n";
        assert_eq!(message_trailers(prose), trailers(&[("Fixes", "F-0a1b2c")]));
        assert!(is_bug_fix("Tidy the queue", &message_trailers(prose)));
        assert_eq!(
            message_trailers("No-detector:\n"),
            trailers(&[("No-detector", "")])
        );
        // Only the four keys, at a line's start.
        assert_eq!(
            message_trailers("  Fixes: F-0a1b2c\nRefs: F-0a1b2c\nSee Fixes: F-0a1b2c\n"),
            vec![]
        );
    }

    #[test]
    fn test_paths() {
        for p in [
            "crates/lil-core/tests/queue.rs",
            "tests/qml/tst_panel.qml",
            "apps/image/qml/tst_panel.qml",
            "tools/queue_test.py",
            "tools/test_queue.py",
            "src/queue_test.cpp",
            "crates/lil-core/src/tests.rs",
            "crates/lil-core/src/tools/tests.rs",
            "crates/lil-core/src/watch/tests.rs",
        ] {
            assert!(is_test_path(p), "{p}");
        }
        for p in [
            "crates/lil-core/src/queue.rs",
            "tests",
            "apps/image/qml/Panel.qml",
            "apps/image/qml/tst_panel.js",
            "src/attest.rs",
            "src/latest_test_data.json.bak",
            // Production Rust files named like tests.
            "crates/lil-cli/src/dev/test_real.rs",
            "crates/lil-testkit/src/test_app.rs",
            "crates/lil-core/src/tools/test_tools.rs",
            "crates/x/src/queue_test.rs",
        ] {
            assert!(!is_test_path(p), "{p}");
        }
    }

    #[test]
    fn the_test_module_starts_at_its_cfg_test() {
        let src = "pub mod a;\n#[cfg(test)]\npub mod fake;\n\nfn run() {}\n\n#[cfg(test)]\n#[allow(x)]\n// the tests\nmod tests {\n    fn t() {}\n}\n";
        assert_eq!(cfg_test_start(src), Some(7));
        assert_eq!(
            cfg_test_start("#[cfg(test)]\npub(crate) mod tests {\n}\n"),
            Some(1)
        );
        assert_eq!(cfg_test_start("#[cfg(test)]\nmod fake;\nfn x() {}\n"), None);
        assert_eq!(cfg_test_start("fn x() {}\n"), None);
    }

    const DIFF: &str = "diff --git a/src/q.rs b/src/q.rs\n\
index 1..2 100644\n\
--- a/src/q.rs\n\
+++ b/src/q.rs\n\
@@ -3,0 +4,2 @@ fn a() {}\n\
+fn stall() {}\n\
+// stall_is_caught\n\
@@ -10 +12 @@ mod tests {\n\
-    fn old() {}\n\
+    fn stall_is_caught() {}\r\n\
diff --git a/tests/x.rs b/tests/x.rs\n\
new file mode 100644\n\
--- /dev/null\n\
+++ b/tests/x.rs\n\
@@ -0,0 +1 @@\n\
+fn queue_resumes() {}\n\
\\ No newline at end of file\n\
diff --git a/gone.rs b/gone.rs\n\
deleted file mode 100644\n\
--- a/gone.rs\n\
+++ /dev/null\n\
@@ -1 +0,0 @@\n\
-fn removed_test() {}\n";

    #[test]
    fn a_path_with_a_space_loses_gits_trailing_tab() {
        let diff = "diff --git a/tests/a b.rs b/tests/a b.rs\n--- a/tests/a b.rs\t\n+++ b/tests/a b.rs\t\n@@ -1 +1 @@\n-x\n+fn spaced() {}\n";
        assert_eq!(
            added_lines(diff),
            vec![AddedFile {
                path: "tests/a b.rs".into(),
                lines: vec![(1, "fn spaced() {}".into())],
            }]
        );
    }

    #[test]
    fn added_lines_are_read_with_their_new_line_numbers() {
        assert_eq!(
            added_lines(DIFF),
            vec![
                AddedFile {
                    path: "src/q.rs".into(),
                    lines: vec![
                        (4, "fn stall() {}".into()),
                        (5, "// stall_is_caught".into()),
                        (12, "    fn stall_is_caught() {}".into()),
                    ],
                },
                AddedFile {
                    path: "tests/x.rs".into(),
                    lines: vec![(1, "fn queue_resumes() {}".into())],
                },
            ]
        );
    }

    #[test]
    fn a_regression_test_is_a_name_on_an_added_test_line() {
        let files = added_lines(DIFF);
        // src/q.rs at head: its test module opens on line 10.
        let src = format!("{}#[cfg(test)]\nmod tests {{\n", "x\n".repeat(9));
        let mut asked = Vec::new();
        let mut at_head = |p: &str| -> Result<String> {
            asked.push(p.to_string());
            Ok(src.clone())
        };
        let mut names = |n: &str| names_a_changed_test(n, &files, &mut at_head).unwrap();
        // In tests/: a test file by its path.
        assert!(names("queue_resumes"));
        // A Rust test path: its last segment.
        assert!(names("x::queue_resumes"));
        // After the test module's #[cfg(test)] (line 12 > 10).
        assert!(names("stall_is_caught"));
        assert!(names("q::tests::stall_is_caught"));
        // Only before it (line 4), or only removed, or part of a longer word: no.
        assert!(!names("stall"));
        assert!(!names("removed_test"));
        assert!(!names("queue"));
        assert!(!names(""));
        assert!(!names("nowhere"));
        // The text at head is read only for the .rs file outside the test paths.
        assert!(asked.iter().all(|p| p == "src/q.rs"), "{asked:?}");
    }

    /// The merge check's cases (Task 7): a fix with no regression test, one with neither a
    /// detector nor a reason, and each valid form.
    #[test] // spec: QA-122
    fn judge_refuses_what_a_bug_fix_lacks_and_accepts_each_valid_form() {
        let known = |n: &str| -> Result<bool> { Ok(n == "stall_is_caught") };
        let run = |c: Commit| judge(&[c], &mut |n| known(n)).unwrap();

        // Valid: a detector, or a reason.
        for t in [
            [
                ("Regression-test", "stall_is_caught"),
                ("Detector", "job_held"),
            ],
            [
                ("regression-test", "stall_is_caught"),
                ("No-detector", "a typo in a label; nothing to detect"),
            ],
        ] {
            assert_eq!(run(commit("a1", "Fix the stall", &t)), vec![], "{t:?}");
        }
        // Every detector of the list is accepted.
        for d in DETECTORS {
            let t = [("Regression-test", "stall_is_caught"), ("Detector", *d)];
            assert_eq!(run(commit("a1", "Fix the stall", &t)), vec![], "{d}");
        }

        let lacks = |c: Commit| -> Vec<String> {
            let f = run(c);
            assert_eq!(f.len(), 1, "{f:?}");
            f[0].lacks.clone()
        };
        // No regression test.
        let l = lacks(commit("b2", "Fix the stall", &[("Detector", "job_held")]));
        assert_eq!(l.len(), 1, "{l:?}");
        assert!(
            l[0].contains("no line `Regression-test: <test name>`"),
            "{l:?}"
        );
        // One that names no test the range adds or changes.
        let l = lacks(commit(
            "b2",
            "Fix the stall",
            &[("Regression-test", "nowhere"), ("Detector", "job_held")],
        ));
        assert!(
            l[0].contains("`Regression-test: nowhere` names no test this range adds or changes"),
            "{l:?}"
        );
        // Neither a detector nor a reason.
        let l = lacks(commit(
            "c3",
            "fix: the stall",
            &[("Regression-test", "stall_is_caught")],
        ));
        assert_eq!(
            l,
            ["no line `Detector: <id>` or `No-detector: <reason>`"],
            "{l:?}"
        );
        // An unknown detector, and an empty reason.
        let l = lacks(commit(
            "d4",
            "Fix the stall",
            &[
                ("Regression-test", "stall_is_caught"),
                ("Detector", "stall_watch"),
            ],
        ));
        assert!(
            l[0].contains("`Detector: stall_watch` is not a known detector"),
            "{l:?}"
        );
        let l = lacks(commit(
            "e5",
            "Fix the stall",
            &[("Regression-test", "stall_is_caught"), ("No-detector", "")],
        ));
        assert_eq!(l, ["`No-detector:` gives no reason"], "{l:?}");
        // Both missing: both said.
        assert_eq!(lacks(commit("f6", "Fixed it", &[])).len(), 2);
        // A Fixes trailer makes a bug fix of any subject.
        assert_eq!(
            lacks(commit("f7", "Add the queue", &[("Fixes", "F-0a1b2c")])).len(),
            2
        );

        // Not bug fixes, and merge commits: nothing asked.
        let mut merge = commit("g8", "Fix the merge", &[]);
        merge.parents = 2;
        let others = [commit("h9", "Fixture data", &[]), merge];
        assert_eq!(judge(&others, &mut |n| known(n)).unwrap(), vec![]);

        // The line names the commit, its subject and what it lacks.
        let f = run(commit(
            "0123456789abcdef",
            "Fix the stall",
            &[("Detector", "job_held")],
        ));
        assert_eq!(
            f[0].line(),
            "0123456 Fix the stall: no line `Regression-test: <test name>`"
        );
    }

    #[test]
    fn ranges() {
        assert_eq!(parse_range("a..b").unwrap(), ("a", "b"));
        assert_eq!(
            parse_range("origin/main..HEAD").unwrap(),
            ("origin/main", "HEAD")
        );
        for bad in ["a...b", "..b", "a..", "a", ""] {
            assert!(parse_range(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn every_git_command_takes_no_optional_lock() {
        let cmd = git_command(Path::new("."), &["log"]);
        assert!(
            cmd.get_envs()
                .any(|(k, v)| k == "GIT_OPTIONAL_LOCKS" && v == Some("0".as_ref())),
        );
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(args[0], "--no-optional-locks");
    }

    // ---- a real repository ------------------------------------------------------------------

    struct Repo {
        _tmp: tempfile::TempDir,
        dir: std::path::PathBuf,
    }

    impl Repo {
        fn new() -> Repo {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path().join("repo");
            std::fs::create_dir_all(&dir).unwrap();
            let r = Repo { _tmp: tmp, dir };
            r.git(&["-c", "init.defaultBranch=main", "init", "-q"]);
            r.git(&["config", "user.name", "Fix Check Test"]);
            r.git(&["config", "user.email", "fix-check@test.invalid"]);
            r.git(&["config", "commit.gpgsign", "false"]);
            r.git(&["config", "core.autocrlf", "false"]);
            r
        }

        fn git(&self, args: &[&str]) -> String {
            let out = Command::new("git")
                .arg("-C")
                .arg(&self.dir)
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env(
                    "GIT_CONFIG_GLOBAL",
                    if cfg!(windows) { "NUL" } else { "/dev/null" },
                )
                .output()
                .expect("git must be installed");
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        }

        fn write(&self, rel: &str, text: &str) {
            let p = self.dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }

        fn commit(&self, message: &str) -> String {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "--allow-empty", "-m", message]);
            self.git(&["rev-parse", "HEAD"])
        }
    }

    const LIB: &str =
        "pub fn stall() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn old() {}\n}\n";

    #[test] // spec: QA-122
    fn check_reads_a_real_range() {
        let r = Repo::new();
        r.write("src/lib.rs", LIB);
        let base = r.commit("Add the queue");

        // Valid: a new test in tests/, a detector.
        r.write("tests/stall.rs", "#[test]\nfn stall_is_caught() {}\n");
        r.commit(
            "Fix the queue stall\n\nRegression-test: stall_is_caught\nDetector: job_held\nCo-Authored-By: Someone <fix-check@test.invalid>",
        );
        // Valid: a test added in the source file's test module, and a reason.
        let with_resumes = LIB.replace(
            "fn old() {}",
            "fn old() {}\n    #[test]\n    fn resumes() {}",
        );
        r.write("src/lib.rs", &with_resumes);
        r.commit("fix(core): resume\n\nRegression-test: lib::tests::resumes\nNo-detector: a wrong constant; nothing to watch");
        // Valid: the lines above the Co-Authored-By paragraph, outside git's trailer block.
        r.commit(
            "Fix the queue stall again\n\nRegression-test: stall_is_caught\nDetector: job_held\n\nCo-Authored-By: Someone <fix-check@test.invalid>",
        );
        // No trailers at all.
        let bare = r.commit("Fix the log cap");
        // A `Fixes:` line followed by prose: a bug fix, lacking both.
        let prose = r.commit(
            "Tidy the queue\n\nFixes: F-0a1b2d\nThe queue held a job after a resume.\n\nCo-Authored-By: Someone <fix-check@test.invalid>",
        );
        // A name only outside the test module, and an empty reason.
        r.write(
            "src/lib.rs",
            &format!("pub fn halts() {{}}\n{with_resumes}"),
        );
        let outside =
            r.commit("Add halts\n\nFixes: F-0a1b2c\nRegression-test: halts\nNo-detector:");
        // Not a fix.
        r.commit("Fixture for the queue");
        // A merge commit is skipped.
        r.git(&["checkout", "-q", "-b", "side", &base]);
        r.write("side.txt", "x\n");
        r.commit("Add side");
        r.git(&["checkout", "-q", "main"]);
        r.git(&["merge", "-q", "--no-ff", "-m", "Fix merge of side", "side"]);
        let head = r.git(&["rev-parse", "HEAD"]);

        let found = check(&r.dir, &base, &head).unwrap();
        let lines: Vec<String> = found.iter().map(Failure::line).collect();
        assert_eq!(found.len(), 3, "{lines:#?}");
        assert_eq!(found[0].sha, outside, "{lines:#?}");
        assert_eq!(
            found[0].lacks,
            [
                "`Regression-test: halts` names no test this range adds or changes",
                "`No-detector:` gives no reason"
            ],
            "{lines:#?}"
        );
        assert_eq!(found[1].sha, prose, "{lines:#?}");
        assert_eq!(found[1].lacks.len(), 2, "{lines:#?}");
        assert_eq!(found[2].sha, bare);
        assert_eq!(
            lines[2],
            format!(
                "{} Fix the log cap: no line `Regression-test: <test name>`; no line `Detector: <id>` or `No-detector: <reason>`",
                &bare[..7]
            )
        );

        // Short names and refs resolve; a bad range is an error, never a pass.
        assert_eq!(check(&r.dir, &base, "main").unwrap().len(), 3);
        assert!(check(&r.dir, "nowhere", "main").is_err());
        assert!(check(&r.dir, "-x", "main").is_err());
        assert_eq!(check(&r.dir, &head, &head).unwrap(), vec![]);
    }

    /// Renames are detected: a test file moved unchanged adds no test lines.
    #[test] // spec: QA-122
    fn a_moved_test_file_adds_no_tests() {
        let r = Repo::new();
        r.write(
            "tests/old.rs",
            "#[test]\nfn old_case() {}\n#[test]\nfn other() {}\n",
        );
        let base = r.commit("Add the tests");
        r.git(&["mv", "tests/old.rs", "tests/new.rs"]);
        let moved = r.commit("Fix the layout\n\nRegression-test: old_case\nNo-detector: a move");
        let found = check(&r.dir, &base, &moved).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(
            found[0].lacks,
            ["`Regression-test: old_case` names no test this range adds or changes"]
        );
    }
}
