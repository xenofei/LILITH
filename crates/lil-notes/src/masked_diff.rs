//! The change to a checkout git file that `notes.checkout_changed` and `lil dev notes
//! accept-checkout-git` show: a unified diff of the runner's copy against the file now, with
//! credentials masked (Appendix K, "The runner"). Git config often holds a token in a remote's
//! URL, a header or a key of its own, and the message lands in logs and terminals.
//!
//! A config file is shown with each key by its full dotted name (`filter.secret.clean = …`), so
//! the owner, asked to accept it, sees which setting changed, and a section header is never
//! masked. A value that names a command is never hidden: it is shown with a warning instead
//! (filters, drivers, helpers, editors, pagers, `diff.external`, `core.fsmonitor`,
//! `core.sshCommand`, `core.askPass`, `gpg.program` and every alias).

/// What stands in for a masked part.
pub const MASK: &str = "<masked>";

/// How many unchanged lines a hunk shows around a change.
const CONTEXT: usize = 3;

/// Above this many line pairs, the diff shows every old line removed and every new line added,
/// so a huge file can't take long.
const MAX_CELLS: usize = 4_000_000;

/// A `name=` (spaces allowed around `=`) whose name ends in one of these masks what follows.
const SECRET_NAMES: [&str; 4] = ["password", "token", "secret", "key"];

/// A config key whose last dotted part holds one of these has its whole value masked.
const SECRET_KEY_PARTS: [&str; 5] = ["pass", "token", "secret", "auth", "cred"];

/// `line` with its credentials masked: URL userinfo (`https://user:tok@host` becomes
/// `https://<masked>@host`, a `#` in it included), what follows `password=`, `token=`,
/// `secret=` or `key=` anywhere, everything after `Authorization:`, and the credential after
/// `basic` or `bearer`, in any case.
pub fn mask_line(line: &str) -> String {
    mask_headers(&mask_assignments(&mask_userinfo(line)))
}

fn mask_userinfo(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find("://") {
        let start = at + 3;
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        // The authority ends at the path or the end of the URL; a `#` or `?` in a password
        // doesn't end it, so the userinfo runs to the last `@` before the host.
        let end = after
            .find(|c: char| c.is_whitespace() || "/\"'<>".contains(c))
            .unwrap_or(after.len());
        match after[..end].rfind('@') {
            Some(user_end) => {
                out.push_str(MASK);
                out.push_str(&after[user_end..end]);
            }
            None => out.push_str(&after[..end]),
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

fn mask_assignments(line: &str) -> String {
    let lower = line.to_ascii_lowercase();
    let mut out = String::new();
    let mut at = 0;
    while let Some(eq) = line[at..].find('=').map(|p| p + at) {
        let name_end = line[..eq].trim_end().len();
        let name_start = lower[..name_end]
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || "_.-".contains(c)))
            .map_or(0, |p| p + 1);
        let name = &lower[name_start..name_end];
        let value_start = eq + 1 + (line[eq + 1..].len() - line[eq + 1..].trim_start().len());
        let value_end = line[value_start..]
            .find(|c: char| c.is_whitespace() || ";&\"'".contains(c))
            .map_or(line.len(), |p| p + value_start);
        if SECRET_NAMES.iter().any(|w| name.ends_with(w)) && value_end > value_start {
            out.push_str(&line[at..value_start]);
            out.push_str(MASK);
            at = value_end;
        } else {
            out.push_str(&line[at..=eq]);
            at = eq + 1;
        }
    }
    out.push_str(&line[at..]);
    out
}

fn mask_headers(line: &str) -> String {
    let lower = line.to_ascii_lowercase();
    if let Some(at) = lower.find("authorization:") {
        let end = at + "authorization:".len();
        if !line[end..].trim().is_empty() {
            return format!("{} {MASK}", &line[..end]);
        }
        return line.to_string();
    }
    let mut out = String::new();
    let mut at = 0;
    loop {
        let found = ["basic", "bearer"]
            .iter()
            .filter_map(|word| {
                let mut from = at;
                while let Some(p) = lower[from..].find(word).map(|p| p + from) {
                    let before = lower[..p].chars().next_back();
                    let after = lower[p + word.len()..].chars().next();
                    if !before.is_some_and(|c| c.is_ascii_alphanumeric())
                        && after.is_some_and(|c| c == ' ' || c == '\t')
                    {
                        return Some(p + word.len());
                    }
                    from = p + word.len();
                }
                None
            })
            .min();
        let Some(word_end) = found else { break };
        let start = word_end + (line[word_end..].len() - line[word_end..].trim_start().len());
        let end = line[start..]
            .find(|c: char| c.is_whitespace() || "\"'".contains(c))
            .map_or(line.len(), |p| p + start);
        if end == start {
            out.push_str(&line[at..word_end]);
            at = word_end;
            continue;
        }
        out.push_str(&line[at..start]);
        out.push_str(MASK);
        at = end;
    }
    out.push_str(&line[at..]);
    out
}

/// One line as the diff compares it (`raw`, unmasked) and as it is shown, with the warning
/// shown under it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Line {
    raw: String,
    shown: String,
    warning: Option<String>,
}

/// How a continued value's next line is shown.
#[derive(Debug, Clone, Copy)]
enum Continued {
    Hidden,
    Raw,
    Masked,
}

/// Whether `key` (its full dotted name) runs a program.
fn is_command(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    let first = lower.split('.').next().unwrap_or_default();
    let last = lower.rsplit('.').next().unwrap_or_default();
    ["clean", "smudge", "textconv", "command"].contains(&last)
        || [
            "diff.external",
            "core.fsmonitor",
            "core.sshcommand",
            "core.askpass",
            "core.editor",
            "core.pager",
            "sequence.editor",
            "gpg.program",
        ]
        .contains(&lower.as_str())
        || (first == "credential" && last == "helper")
        || (first == "gpg" && last == "program")
        || (first == "filter" && last == "process")
        || (first == "merge" && last == "driver")
        || first == "alias"
}

/// Whether a value goes on to the next line (it ends in an odd run of `\`).
fn continues(text: &str) -> bool {
    text.chars().rev().take_while(|&c| c == '\\').count() % 2 == 1
}

/// Where the section header at the start of `text` (`[…]`) ends, outside quotes.
fn header_end(text: &str) -> Option<usize> {
    let mut quoted = false;
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            ']' if !quoted => return Some(i),
            _ => {}
        }
    }
    None
}

/// The dotted name of a section header: `[filter "secret"]` is `filter.secret`.
fn section_name(header: &str) -> String {
    let inner = header.trim_start_matches('[').trim_end_matches(']').trim();
    match inner.split_once(char::is_whitespace) {
        Some((name, sub)) => {
            let sub = sub.trim().trim_matches('"');
            format!("{name}.{}", sub.replace("\\\"", "\"").replace("\\\\", "\\"))
        }
        None => inner.to_string(),
    }
}

/// A config file's lines: each variable by its full dotted name, masked as its key and value
/// say; each section header shown, never masked but for URL userinfo.
fn config_lines(text: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut section = String::new();
    let mut continued: Option<Continued> = None;
    for line in text.lines() {
        if let Some(how) = continued.take() {
            let shown = match how {
                Continued::Hidden => {
                    let indent = &line[..line.len() - line.trim_start().len()];
                    format!("{indent}{MASK}")
                }
                Continued::Raw => line.to_string(),
                Continued::Masked => mask_line(line),
            };
            if continues(line) {
                continued = Some(how);
            }
            lines.push(Line {
                raw: line.to_string(),
                shown,
                warning: None,
            });
            continue;
        }
        let indent = &line[..line.len() - line.trim_start().len()];
        let body = line.trim_start();
        let mut variable = Some(body);
        if body.starts_with('[')
            && let Some(close) = header_end(body)
        {
            let header = &body[..=close];
            section = section_name(header);
            lines.push(Line {
                raw: format!("{indent}{header}"),
                shown: format!("{indent}{}", mask_userinfo(header)),
                warning: None,
            });
            let rest = body[close + 1..].trim();
            variable = (!rest.is_empty()).then_some(rest);
        }
        let Some(var) = variable else { continue };
        if var.is_empty() || var.starts_with('#') || var.starts_with(';') {
            lines.push(Line {
                raw: line.to_string(),
                shown: mask_line(line),
                warning: None,
            });
            continue;
        }
        let (name, value) = match var.split_once('=') {
            Some((name, value)) => (name.trim(), Some(value.trim())),
            None => (var.trim(), None),
        };
        let key = if section.is_empty() {
            name.to_string()
        } else {
            format!("{section}.{name}")
        };
        let shown_key = mask_userinfo(&key);
        let Some(value) = value else {
            lines.push(Line {
                raw: format!("{indent}{key}"),
                shown: format!("{indent}{shown_key}"),
                warning: None,
            });
            continue;
        };
        let raw = format!("{indent}{key} = {value}");
        let last = name.to_ascii_lowercase();
        let secret_key = SECRET_KEY_PARTS.iter().any(|w| last.contains(w));
        let masked = if secret_key {
            MASK.to_string()
        } else {
            mask_line(value)
        };
        let (shown, warning, how) = if masked != value && is_command(&key) {
            (
                format!("{indent}{shown_key} = {value}"),
                Some(format!(
                    "{shown_key} runs a program: its value is shown unmasked, though it looks \
                     like it holds a credential"
                )),
                Continued::Raw,
            )
        } else if secret_key {
            (
                format!("{indent}{shown_key} = {masked}"),
                None,
                Continued::Hidden,
            )
        } else {
            (
                format!("{indent}{shown_key} = {masked}"),
                None,
                Continued::Masked,
            )
        };
        if continues(value) {
            continued = Some(how);
        }
        lines.push(Line {
            raw,
            shown,
            warning,
        });
    }
    lines
}

/// Any other file's lines, each masked with [`mask_line`].
fn plain_lines(text: &str) -> Vec<Line> {
    text.lines()
        .map(|line| Line {
            raw: line.to_string(),
            shown: mask_line(line),
            warning: None,
        })
        .collect()
}

/// A unified diff of `old` against `new`, labelled `old_label` and `new_label`, masked: a
/// `config` file line by line as [`config_lines`] shows it, any other with [`mask_line`]. The
/// diff compares the lines unmasked, so a changed secret shows as a changed line. `None` for a
/// side means there was no file; equal sides give an empty string.
pub fn unified(
    old: Option<&str>,
    new: Option<&str>,
    old_label: &str,
    new_label: &str,
    config: bool,
) -> String {
    if old == new {
        return String::new();
    }
    let lines = |text: Option<&str>| match text {
        Some(text) if config => config_lines(text),
        Some(text) => plain_lines(text),
        None => Vec::new(),
    };
    let (a, b) = (lines(old), lines(new));
    let ops = edit_script(&a, &b);
    let side = |text: Option<&str>, label: &str| {
        if text.is_some() {
            label.to_string()
        } else {
            format!("{label} (no file)")
        }
    };
    let mut out = format!(
        "--- {}\n+++ {}\n",
        side(old, old_label),
        side(new, new_label)
    );
    let changes: Vec<usize> = (0..ops.len()).filter(|&i| ops[i].kind != ' ').collect();
    let mut i = 0;
    while i < changes.len() {
        let first = changes[i];
        let mut last = first;
        while i + 1 < changes.len() && changes[i + 1] - last <= 2 * CONTEXT {
            i += 1;
            last = changes[i];
        }
        i += 1;
        let start = first.saturating_sub(CONTEXT);
        let end = (last + CONTEXT + 1).min(ops.len());
        let hunk = &ops[start..end];
        let old_count = hunk.iter().filter(|op| op.kind != '+').count();
        let new_count = hunk.iter().filter(|op| op.kind != '-').count();
        let line_no = |at: usize, count: usize| if count == 0 { at } else { at + 1 };
        out.push_str(&format!(
            "@@ -{},{old_count} +{},{new_count} @@\n",
            line_no(hunk[0].old_at, old_count),
            line_no(hunk[0].new_at, new_count)
        ));
        for op in hunk {
            out.push(op.kind);
            out.push_str(&op.line.shown);
            out.push('\n');
            if let Some(warning) = &op.line.warning {
                out.push_str(&format!("! warning: {warning}\n"));
            }
        }
    }
    out
}

/// One line of the edit script: `' '` kept, `'-'` removed, `'+'` added, with how many old and
/// new lines come before it.
struct Op<'a> {
    kind: char,
    line: &'a Line,
    old_at: usize,
    new_at: usize,
}

/// The shortest edit script from `a` to `b`, by the longest common subsequence of the lines'
/// unmasked text.
fn edit_script<'a>(a: &'a [Line], b: &'a [Line]) -> Vec<Op<'a>> {
    let (n, m) = (a.len(), b.len());
    let mut ops = Vec::new();
    let (mut i, mut j) = (0, 0);
    if n.saturating_mul(m) <= MAX_CELLS {
        // lcs[i][j]: the longest common subsequence of a[i..] and b[j..].
        let mut lcs = vec![vec![0u32; m + 1]; n + 1];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                lcs[i][j] = if a[i].raw == b[j].raw {
                    lcs[i + 1][j + 1] + 1
                } else {
                    lcs[i + 1][j].max(lcs[i][j + 1])
                };
            }
        }
        while i < n && j < m {
            if a[i].raw == b[j].raw {
                ops.push(Op {
                    kind: ' ',
                    line: &b[j],
                    old_at: i,
                    new_at: j,
                });
                i += 1;
                j += 1;
            } else if lcs[i + 1][j] >= lcs[i][j + 1] {
                ops.push(Op {
                    kind: '-',
                    line: &a[i],
                    old_at: i,
                    new_at: j,
                });
                i += 1;
            } else {
                ops.push(Op {
                    kind: '+',
                    line: &b[j],
                    old_at: i,
                    new_at: j,
                });
                j += 1;
            }
        }
    }
    while i < n {
        ops.push(Op {
            kind: '-',
            line: &a[i],
            old_at: i,
            new_at: j,
        });
        i += 1;
    }
    while j < m {
        ops.push(Op {
            kind: '+',
            line: &b[j],
            old_at: i,
            new_at: j,
        });
        j += 1;
    }
    ops
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: QA-095
    fn every_credential_form_is_masked_by_value() {
        for (line, masked) in [
            (
                "\turl = https://user:ab#tok@host.invalid/r",
                "\turl = https://<masked>@host.invalid/r",
            ),
            ("token=tok", "token=<masked>"),
            (
                "\textraheader = AUTHORIZATION: basic dXNlcjp0b2s=",
                "\textraheader = AUTHORIZATION: <masked>",
            ),
            (
                "\textraHeader = Authorization: Bearer tok",
                "\textraHeader = Authorization: <masked>",
            ),
            (
                "Bearer tok and basic dXNlcjp0b2s=",
                "Bearer <masked> and basic <masked>",
            ),
            (
                "\thelper = \"!f() { echo password=tok; }; f\"",
                "\thelper = \"!f() { echo password=<masked>; }; f\"",
            ),
            ("x apikey=tok y", "x apikey=<masked> y"),
            ("secret = tok", "secret = <masked>"),
        ] {
            assert_eq!(mask_line(line), masked, "{line}");
        }
    }

    #[test] // spec: QA-095
    fn credentials_are_masked() {
        for (line, masked) in [
            (
                "\turl = https://user:tok123@github.example.invalid/o/r.git",
                "\turl = https://<masked>@github.example.invalid/o/r.git",
            ),
            (
                "\turl = https://tok123@host.invalid",
                "\turl = https://<masked>@host.invalid",
            ),
            (
                "a http://u:p@one.invalid and ssh://git@two.invalid:22/x",
                "a http://<masked>@one.invalid and ssh://<masked>@two.invalid:22/x",
            ),
            ("\ttoken = s3cr3t", "\ttoken = <masked>"),
            ("\tGitHubToken=s3cr3t", "\tGitHubToken=<masked>"),
            ("\tpassword = hunter2", "\tpassword = <masked>"),
            ("\tclientSecret = s3cr3t", "\tclientSecret = <masked>"),
        ] {
            assert_eq!(mask_line(line), masked, "{line}");
        }
        // Nothing else is touched: no userinfo, no secret-like name.
        for line in [
            "\turl = https://host.invalid/o/r.git",
            "\temail = someone@host.invalid",
            "[remote \"origin\"]",
            "\tclean = echo filter",
        ] {
            assert_eq!(mask_line(line), line);
        }
    }

    #[test] // spec: QA-095
    fn a_config_shows_full_keys_masks_by_key_and_never_hides_a_command() {
        let diff = unified(
            None,
            Some(
                "[url \"https://user:tok@host.invalid/\"]\n\
                 \tinsteadOf = https://tok@host.invalid/\n\
                 [credential \"https://u:tok@host.invalid\"]\n\
                 \thelper = \"!f() { echo password=tok; }; f\"\n\
                 [http \"https://github.example.invalid/\"]\n\
                 \textraheader = AUTHORIZATION: basic dXNlcjp0b2s=\n\
                 [sendemail]\n\
                 \tsmtpPass = tok\n\
                 \tpassword = tok\\\n\
                 \tmore-tok\n\
                 [remote \"origin\"]\n\
                 \turl = https://ghp_tok@host.invalid/r\n\
                 \ttoken=tok\n\
                 [filter \"secret\"] clean = echo HIDDEN\n\
                 [filter \"x\"]\n\
                 \tsmudge = echo token=tok\n",
            ),
            "a",
            "b",
            true,
        );
        for line in [
            "+[url \"https://<masked>@host.invalid/\"]\n",
            "+\turl.https://<masked>@host.invalid/.insteadOf = https://<masked>@host.invalid/\n",
            "+[credential \"https://<masked>@host.invalid\"]\n",
            "+\thttp.https://github.example.invalid/.extraheader = AUTHORIZATION: <masked>\n",
            "+\tsendemail.smtpPass = <masked>\n",
            "+\tsendemail.password = <masked>\n+\t<masked>\n",
            "+\tremote.origin.url = https://<masked>@host.invalid/r\n",
            "+\tremote.origin.token = <masked>\n",
            // A section header is never masked, and the command shows in full.
            "+[filter \"secret\"]\n+filter.secret.clean = echo HIDDEN\n",
            // A masked value of a command key is shown, with a warning.
            "+\tcredential.https://<masked>@host.invalid.helper = \"!f() { echo password=tok; }; \
             f\"\n! warning: credential.https://<masked>@host.invalid.helper runs a program",
            "+\tfilter.x.smudge = echo token=tok\n! warning: filter.x.smudge runs a program",
        ] {
            assert!(diff.contains(line), "{line:?} in\n{diff}");
        }
        // Only the two commands show a credential.
        let shown: Vec<&str> = diff.lines().filter(|l| l.contains("=tok")).collect();
        assert_eq!(shown.len(), 2, "{shown:?}");
        assert!(
            !diff.contains("dXNl") && !diff.contains("more-tok"),
            "{diff}"
        );
    }

    #[test] // spec: QA-095
    fn every_key_that_runs_a_program_shows_its_value() {
        // L-R6-1: each value looks like a credential, and each key runs a program.
        let diff = unified(
            None,
            Some(
                "[core]\n\taskPass = ask password=tok\n\teditor = ed token=tok\n\tpager = less \
                 key=tok\n[filter \"f\"]\n\tprocess = run --token=tok\n[merge \"m\"]\n\tdriver = \
                 merge secret=tok\n[sequence]\n\teditor = ed password=tok\n[alias]\n\tst = !echo \
                 token=tok\n",
            ),
            "a",
            "b",
            true,
        );
        for key in [
            "core.askPass",
            "core.editor",
            "core.pager",
            "filter.f.process",
            "merge.m.driver",
            "sequence.editor",
            "alias.st",
        ] {
            assert!(
                diff.contains(&format!("! warning: {key} runs a program")),
                "{key} in\n{diff}"
            );
        }
        assert!(!diff.contains(MASK), "{diff}");
    }

    #[test] // spec: QA-095
    fn the_diff_shows_only_the_changed_lines_masked() {
        let old = "[core]\n\tbare = false\n[remote \"origin\"]\n\turl = https://host.invalid/r\n";
        let new = "[core]\n\tbare = false\n[remote \"origin\"]\n\turl = https://u:tok123@host.invalid/r\n[filter \"evil\"]\n\tclean = echo hi\n\ttoken = abc123\n";
        let diff = unified(Some(old), Some(new), "recorded", "now", true);
        assert!(
            diff.starts_with("--- recorded\n+++ now\n@@ -1,4 +1,7 @@\n"),
            "{diff}"
        );
        assert!(
            diff.contains("-\tremote.origin.url = https://host.invalid/r\n"),
            "{diff}"
        );
        assert!(
            diff.contains("+\tremote.origin.url = https://<masked>@host.invalid/r\n"),
            "{diff}"
        );
        assert!(
            diff.contains("+[filter \"evil\"]\n+\tfilter.evil.clean = echo hi\n"),
            "{diff}"
        );
        assert!(diff.contains("+\tfilter.evil.token = <masked>\n"), "{diff}");
        assert!(
            !diff.contains("tok123") && !diff.contains("abc123"),
            "{diff}"
        );
        assert!(diff.contains(" [core]\n"), "{diff}");
        // A changed secret still shows as a change.
        let rotated = unified(
            Some("[x]\n\ttoken = one\n"),
            Some("[x]\n\ttoken = two\n"),
            "a",
            "b",
            true,
        );
        assert!(
            rotated.contains("-\tx.token = <masked>\n+\tx.token = <masked>\n"),
            "{rotated}"
        );
        // A file that appeared, a file that isn't a config, and equal sides.
        let added = unified(None, Some("*.qml filter=evil\n"), "recorded", "now", false);
        assert!(added.contains("--- recorded (no file)"), "{added}");
        assert!(
            added.contains("@@ -0,0 +1,1 @@\n+*.qml filter=evil\n"),
            "{added}"
        );
        assert_eq!(unified(Some(old), Some(old), "a", "b", true), "");
        // Far-apart changes make two hunks.
        let lines: Vec<String> = (0..30).map(|n| format!("line {n}")).collect();
        let a = lines.join("\n");
        let b = a
            .replace("line 2\n", "line two\n")
            .replace("line 25\n", "line 25b\n");
        assert_eq!(
            unified(Some(&a), Some(&b), "a", "b", false)
                .matches("@@ -")
                .count(),
            2
        );
    }
}
