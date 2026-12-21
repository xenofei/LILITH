//! The backups' owner-facing words name no internal id, field or code (OPS-087, OPS-103,
//! OPS-109): the Backups panel's and the Diagnostics status lines' words (their QML and JS),
//! `lil backup`'s printed lines, and the messages the backup and integrity code gives (`lil
//! doctor`'s backup lines and the refusals and errors of the `backup.*` and
//! `integrity.mismatch` codes, which live in `lil-core`'s backup modules and tools).
//!
//! The test reads those sources and takes each string literal that reads as words for you: one
//! that starts with a capital letter and has a space, or one that starts with a `<field>: `
//! prefix. Placeholders (`{…}` in a Rust format string, `<…>` in the words), command and file
//! names are taken out first. What is left must hold no `snake_case` word, no dotted code
//! (`backup.tool`), no `camelCase` word and no argument name used as a label (`destination: `).
//! Comments, log lines (`tracing::…!`), SQL and test modules are not read.

use std::path::{Path, PathBuf};

/// Command and file names the words may hold.
const ALLOWED: &[&str] = &[
    "lil backup reconnect",
    "lil backup run",
    "lil backup",
    "lil dev fetch-tools",
    "lil doctor",
    "restic.exe",
    "LILITH-Backups",
];

/// File extensions: a dotted word with one of these is a file name.
const EXTENSIONS: &[&str] = &[
    "toml", "yaml", "yml", "json", "jsonl", "md", "txt", "exe", "db", "log",
];

/// Argument names that must not label words.
const FIELDS: &[&str] = &[
    "destination",
    "id",
    "kind",
    "tag",
    "to",
    "what",
    "label",
    "path",
    "ref",
    "full",
    "volume_guid",
    "repo_id",
    "snapshot_id",
    "findings_cut",
    "backup_id",
];

const SQL: &[&str] = &[
    "SELECT", "INSERT", "UPDATE", "DELETE", "CREATE", "ALTER", "PRAGMA", "WITH",
];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

/// The files read: (path from the repository root, whether it is Rust).
fn sources() -> Vec<(PathBuf, bool)> {
    let root = repo();
    let mut out = Vec::new();
    for (dir, exts) in [
        ("apps/lil-ui-kit/qml/panels/backups", &["qml", "js"][..]),
        ("crates/lil-core/src/backup", &["rs"][..]),
    ] {
        let mut names: Vec<PathBuf> = std::fs::read_dir(root.join(dir))
            .unwrap_or_else(|e| panic!("{dir}: {e}"))
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| exts.iter().any(|e| x == *e)))
            .collect();
        names.sort();
        out.extend(names.into_iter().map(|p| {
            let rust = p.extension().is_some_and(|x| x == "rs");
            (p, rust)
        }));
    }
    for (file, rust) in [
        (
            "apps/lil-ui-kit/qml/panels/diagnostics/StatusLines.qml",
            false,
        ),
        (
            "apps/lil-ui-kit/qml/panels/diagnostics/DiagnosticsText.js",
            false,
        ),
        (
            "apps/lil-ui-kit/qml/panels/diagnostics/DiagnosticsPanel.qml",
            false,
        ),
        ("crates/lil-core/src/tools/backup_tools.rs", true),
        ("crates/lil-core/src/tools/integrity_tools.rs", true),
        ("crates/lil-cli/src/user/backup.rs", true),
    ] {
        out.push((root.join(file), rust));
    }
    out
}

/// The string literals of `line`: double-quoted, and single-quoted too in QML and JS.
fn literals(line: &str, rust: bool) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '"' || (!rust && c == '\'') {
            let mut text = String::new();
            let mut j = i + 1;
            while j < chars.len() && chars[j] != c {
                if chars[j] == '\\' && j + 1 < chars.len() {
                    j += 1;
                }
                text.push(chars[j]);
                j += 1;
            }
            out.push(text);
            i = j + 1;
        } else if !rust && c == '/' && chars.get(i + 1) == Some(&'/') {
            break;
        } else {
            i += 1;
        }
    }
    out
}

/// `text` with every `open … close` span taken out.
fn without(text: &str, open: char, close: char) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in text.chars() {
        if c == open {
            depth += 1;
        } else if c == close && depth > 0 {
            depth -= 1;
        } else if depth == 0 {
            out.push(c);
        }
    }
    out
}

/// The leading `<word>: ` of `text`, if it has one.
fn label(text: &str) -> Option<&str> {
    let (word, _) = text.split_once(": ")?;
    (!word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_lowercase() || c == '_' || c == '.'))
    .then_some(word)
}

/// Whether `text` reads as words for you (module docs).
fn is_words(text: &str) -> bool {
    let t = text.trim();
    if label(t).is_some() {
        return true;
    }
    let mut chars = t.chars();
    let starts = chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c == ' ' || c == '\'');
    starts && t.contains(' ') && !SQL.iter().any(|k| t.starts_with(k))
}

/// The internal names `text` holds (module docs).
fn internal_names(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    if let Some(word) = label(text.trim())
        && (FIELDS.contains(&word) || word.contains('_') || word.contains('.'))
    {
        found.push(format!("{word}: "));
    }
    for raw in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.')) {
        let word = raw.trim_matches('.');
        if word.is_empty() {
            continue;
        }
        let lower_start = word.starts_with(|c: char| c.is_ascii_lowercase());
        if lower_start && word.contains('_') {
            found.push(word.to_string());
        } else if let Some((left, right)) = word.rsplit_once('.') {
            let file = EXTENSIONS.contains(&right);
            if lower_start && left.len() >= 2 && !right.is_empty() && !file {
                found.push(word.to_string());
            }
        } else if lower_start && word.chars().any(|c| c.is_ascii_uppercase()) {
            found.push(word.to_string());
        }
    }
    found
}

/// Every literal of the sources that reads as words and names something internal.
fn offenders() -> Vec<String> {
    let mut out = Vec::new();
    for (path, rust) in sources() {
        let text =
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let text = if rust {
            let code = text.split("\n#[cfg(test)]").next().unwrap_or_default();
            // A string continued with `\` at a line's end, joined as Rust reads it; the lines
            // it took stay as empty lines, so the line numbers hold.
            let mut joined = String::new();
            let mut lines = code.split('\n');
            while let Some(line) = lines.next() {
                if let Some(head) = line.strip_suffix('\\') {
                    joined.push_str(head);
                    let mut taken = 0;
                    for next in lines.by_ref() {
                        taken += 1;
                        let next = next.trim_start();
                        if let Some(more) = next.strip_suffix('\\') {
                            joined.push_str(more);
                        } else {
                            joined.push_str(next);
                            break;
                        }
                    }
                    joined.push('\n');
                    joined.push_str(&"\n".repeat(taken));
                } else {
                    joined.push_str(line);
                    joined.push('\n');
                }
            }
            joined
        } else {
            text
        };
        let mut in_log = false;
        for (n, line) in text.lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("//") {
                continue;
            }
            if rust && trimmed.contains("tracing::") {
                in_log = true;
            }
            if !in_log {
                for literal in literals(line, rust) {
                    let mut words = without(&without(&literal, '{', '}'), '<', '>');
                    for allowed in ALLOWED {
                        words = words.replace(allowed, "");
                    }
                    if !is_words(&words) {
                        continue;
                    }
                    let names = internal_names(&words);
                    if !names.is_empty() {
                        out.push(format!(
                            "{}:{}: {literal:?} names {names:?}",
                            path.strip_prefix(repo()).unwrap_or(&path).display(),
                            n + 1
                        ));
                    }
                }
            }
            if in_log && (trimmed.contains(");") || trimmed.ends_with(')')) {
                in_log = false;
            }
        }
    }
    out
}

#[test] // spec: OPS-087, OPS-103, OPS-109
fn the_backups_words_name_no_internal_id_field_or_code() {
    let found = offenders();
    assert!(
        found.is_empty(),
        "internal names in owner-facing words:\n{}",
        found.join("\n")
    );
}

/// The scan itself finds each kind of name, and leaves placeholders, commands and file names.
#[test] // spec: OPS-103
fn the_scan_finds_each_kind_of_internal_name() {
    for (words, name) in [
        (
            "volume_guid: that drive holds a backup destination already.",
            "volume_guid: ",
        ),
        (
            "Restic failed with backup.tool, so nothing was saved.",
            "backup.tool",
        ),
        ("The drive's repo_id doesn't match.", "repo_id"),
        ("The findingsCut list is long.", "findingsCut"),
        (
            "destination: no backup destination has this id.",
            "destination: ",
        ),
    ] {
        assert!(is_words(words), "{words}");
        assert!(
            internal_names(words).iter().any(|n| n == name),
            "{words}: {:?}",
            internal_names(words)
        );
    }
    let plain = without(
        "Run lil backup reconnect, then open <folder>\\LILITH-Backups in suite.toml.",
        '<',
        '>',
    )
    .replace("lil backup reconnect", "")
    .replace("LILITH-Backups", "");
    assert!(
        internal_names(&plain).is_empty(),
        "{:?}",
        internal_names(&plain)
    );
    assert!(!is_words("backup.status"));
    assert!(!is_words(
        "SELECT path FROM integrity_findings WHERE scope = ?1"
    ));
}
