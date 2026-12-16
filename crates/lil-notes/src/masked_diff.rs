//! The change to a checkout git file that `notes.checkout_changed` and `lil dev notes
//! accept-checkout-git` show: a unified diff of the runner's copy against the file now, with
//! credentials masked (Appendix K, "The runner"). Git config often holds a token in a remote's
//! URL or in a key of its own, and the message lands in logs and terminals.

/// What stands in for a masked part.
pub const MASK: &str = "<masked>";

/// How many unchanged lines a hunk shows around a change.
const CONTEXT: usize = 3;

/// Above this many line pairs, the diff shows every old line removed and every new line added,
/// so a huge file can't take long.
const MAX_CELLS: usize = 4_000_000;

/// `line` with any URL userinfo masked (`https://user:token@host` becomes
/// `https://<masked>@host`) and the value of any `key = value` whose key holds `token`,
/// `password` or `secret`, in any case, masked.
pub fn mask_line(line: &str) -> String {
    mask_value(&mask_userinfo(line))
}

fn mask_userinfo(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find("://") {
        let start = at + 3;
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        let end = after
            .find(|c: char| c.is_whitespace() || "/?#\"'<>".contains(c))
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

fn mask_value(line: &str) -> String {
    let Some((key, _)) = line.split_once('=') else {
        return line.to_string();
    };
    let lower = key.to_ascii_lowercase();
    if ["token", "password", "secret"]
        .iter()
        .any(|word| lower.contains(word))
    {
        format!("{key}= {MASK}")
    } else {
        line.to_string()
    }
}

/// A unified diff of `old` against `new`, labelled `old_label` and `new_label`, every line
/// masked with [`mask_line`]. `None` for a side means there was no file; equal sides give an
/// empty string.
pub fn unified(old: Option<&str>, new: Option<&str>, old_label: &str, new_label: &str) -> String {
    if old == new {
        return String::new();
    }
    let a: Vec<&str> = old.map_or_else(Vec::new, |t| t.lines().collect());
    let b: Vec<&str> = new.map_or_else(Vec::new, |t| t.lines().collect());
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
            out.push_str(&mask_line(op.text));
            out.push('\n');
        }
    }
    out
}

/// One line of the edit script: `' '` kept, `'-'` removed, `'+'` added, with how many old and
/// new lines come before it.
struct Op<'a> {
    kind: char,
    text: &'a str,
    old_at: usize,
    new_at: usize,
}

/// The shortest edit script from `a` to `b`, by the longest common subsequence of lines.
fn edit_script<'a>(a: &[&'a str], b: &[&'a str]) -> Vec<Op<'a>> {
    let (n, m) = (a.len(), b.len());
    let mut ops = Vec::new();
    let (mut i, mut j) = (0, 0);
    if n.saturating_mul(m) <= MAX_CELLS {
        // lcs[i][j]: the longest common subsequence of a[i..] and b[j..].
        let mut lcs = vec![vec![0u32; m + 1]; n + 1];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                lcs[i][j] = if a[i] == b[j] {
                    lcs[i + 1][j + 1] + 1
                } else {
                    lcs[i + 1][j].max(lcs[i][j + 1])
                };
            }
        }
        while i < n && j < m {
            if a[i] == b[j] {
                ops.push(Op {
                    kind: ' ',
                    text: a[i],
                    old_at: i,
                    new_at: j,
                });
                i += 1;
                j += 1;
            } else if lcs[i + 1][j] >= lcs[i][j + 1] {
                ops.push(Op {
                    kind: '-',
                    text: a[i],
                    old_at: i,
                    new_at: j,
                });
                i += 1;
            } else {
                ops.push(Op {
                    kind: '+',
                    text: b[j],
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
            text: a[i],
            old_at: i,
            new_at: j,
        });
        i += 1;
    }
    while j < m {
        ops.push(Op {
            kind: '+',
            text: b[j],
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
            ("\tGitHubToken=s3cr3t", "\tGitHubToken= <masked>"),
            ("\tpassword = hunter2", "\tpassword = <masked>"),
            ("\tclientSecret = s3cr3t", "\tclientSecret = <masked>"),
        ] {
            assert_eq!(mask_line(line), masked, "{line}");
        }
        // Nothing else is touched: no userinfo, no secret-like key.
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
    fn the_diff_shows_only_the_changed_lines_masked() {
        let old = "[core]\n\tbare = false\n[remote \"origin\"]\n\turl = https://host.invalid/r\n";
        let new = "[core]\n\tbare = false\n[remote \"origin\"]\n\turl = https://u:tok123@host.invalid/r\n[filter \"evil\"]\n\tclean = echo hi\n\ttoken = abc123\n";
        let diff = unified(Some(old), Some(new), "recorded", "now");
        assert!(
            diff.starts_with("--- recorded\n+++ now\n@@ -1,4 +1,7 @@\n"),
            "{diff}"
        );
        assert!(diff.contains("-\turl = https://host.invalid/r\n"), "{diff}");
        assert!(
            diff.contains("+\turl = https://<masked>@host.invalid/r\n"),
            "{diff}"
        );
        assert!(
            diff.contains("+[filter \"evil\"]\n+\tclean = echo hi\n"),
            "{diff}"
        );
        assert!(diff.contains("+\ttoken = <masked>\n"), "{diff}");
        assert!(
            !diff.contains("tok123") && !diff.contains("abc123"),
            "{diff}"
        );
        assert!(diff.contains(" [core]\n"), "{diff}");
        // A file that appeared, and equal sides.
        let added = unified(None, Some("*.qml filter=evil\n"), "recorded", "now");
        assert!(added.contains("--- recorded (no file)"), "{added}");
        assert!(
            added.contains("@@ -0,0 +1,1 @@\n+*.qml filter=evil\n"),
            "{added}"
        );
        assert_eq!(unified(Some(old), Some(old), "a", "b"), "");
        // Far-apart changes make two hunks.
        let lines: Vec<String> = (0..30).map(|n| format!("line {n}")).collect();
        let a = lines.join("\n");
        let b = a
            .replace("line 2\n", "line two\n")
            .replace("line 25\n", "line 25b\n");
        assert_eq!(
            unified(Some(&a), Some(&b), "a", "b")
                .matches("@@ -")
                .count(),
            2
        );
    }
}
