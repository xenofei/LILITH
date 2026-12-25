//! The owner-words check (OPS-087, OPS-103, OPS-109): words shown to you name no internal id,
//! field or code. One check, used by `lil-cli`'s source scan (`tests/owner_words.rs`) and by
//! the tests that read the messages the backup and integrity code really gives.
//!
//! [`names_in`] takes placeholders (`{…}` in a Rust format string, `<…>` in the words) and the
//! command and file names of [`ALLOWED`] out of the text first. What is left must hold no
//! `snake_case` word, no dotted code (`backup.tool`; a file name such as `suite.toml` is
//! allowed), no `camelCase` word and no argument name used as a label (`destination: `).
//!
//! The words also hold no run of two or more spaces ([`space_runs`]), the mark of a lost `\`
//! continuation in a Rust literal. Two layouts are spaced on purpose, and the rule leaves them
//! alone: a line's leading indentation, and in a line laid out in columns through a formatter's
//! widths (a placeholder with a width, `{name:<12}` or `{:>w$}`), the gaps between its columns,
//! each a run with a placeholder on both sides. Any other run in such a line still counts.

/// Command and file names the words may hold.
pub const ALLOWED: &[&str] = &[
    "lil backup reconnect",
    "lil backup run",
    "lil backup list",
    "lil backup status",
    "lil backup",
    "lil dev fetch-tools",
    "lil doctor",
    "restic.exe",
    "LILITH-Backups",
];

/// File extensions: a dotted word with one of these is a file name.
pub const EXTENSIONS: &[&str] = &[
    "toml", "yaml", "yml", "json", "jsonl", "md", "txt", "exe", "db", "log",
];

/// Argument names that must not label words.
pub const FIELDS: &[&str] = &[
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

/// SQL's words: a literal that starts with one, or holds two, is SQL, not words.
pub const SQL: &[&str] = &[
    "SELECT",
    "INSERT",
    "UPDATE",
    "DELETE",
    "CREATE",
    "ALTER",
    "PRAGMA",
    "WITH",
    "FROM",
    "WHERE",
    "VALUES",
    "SET",
    "AND",
    "OR",
    "ON",
    "CONFLICT",
    "ORDER",
    "BY",
    "JOIN",
    "INTO",
    "DO",
    "NOTHING",
    "NOT",
    "NULL",
    "IS",
    "LIMIT",
    "AS",
    "IN",
    "TABLE",
    "INTEGER",
    "TEXT",
    "PRIMARY",
    "KEY",
    "DESC",
    "ASC",
    "GROUP",
    "COUNT",
    "EXISTS",
    "RETURNING",
    "REPLACE",
];

/// `text` with every `open … close` span taken out.
pub fn without(text: &str, open: char, close: char) -> String {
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

/// The leading `<word>: ` of `text`, if it has one. Only a word in lowercase is a field's
/// label: `Note: …` is words.
pub fn label(text: &str) -> Option<&str> {
    let (word, _) = text.split_once(": ")?;
    (!word.is_empty()
        && word.starts_with(|c: char| c.is_ascii_lowercase())
        && word
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.'))
    .then_some(word)
}

/// Whether `text` is SQL: it starts with an SQL word, or holds two SQL words in capitals.
pub fn is_sql(text: &str) -> bool {
    let t = text.trim();
    let words: Vec<&str> = t
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| !w.is_empty())
        .collect();
    let first = words.first().is_some_and(|w| SQL.contains(w));
    first || words.iter().filter(|w| SQL.contains(w)).count() >= 2
}

/// Whether a literal of a source is checked: every one that has a space and isn't SQL, and
/// one that is only a label (`"destination: "`).
pub fn is_words(text: &str) -> bool {
    let t = text.trim();
    (t.contains(' ') && !is_sql(t)) || label(text.trim_start()).is_some()
}

/// The internal names `text` holds (module docs), placeholders and allowed names not yet taken
/// out.
pub fn internal_names(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    if let Some(word) = label(text.trim_start())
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

/// `text` with each absolute Windows path (`C:\…`) and each path under a folder's token
/// (`<workspace>/…`), to the next space or `)`, taken out: a path is a value given back, not a
/// name LILITH made up.
pub fn without_paths(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    // `<token>` followed by `/` or `\`.
    let token_path = |i: usize| {
        chars[i] == '<'
            && chars[i + 1..]
                .iter()
                .position(|&c| c == '>')
                .is_some_and(|n| {
                    n > 0
                        && chars[i + 1..=i + n]
                            .iter()
                            .all(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                        && matches!(chars.get(i + n + 2), Some('/' | '\\'))
                })
    };
    while i < chars.len() {
        let starts = (chars[i].is_ascii_alphabetic()
            && chars.get(i + 1) == Some(&':')
            && chars.get(i + 2) == Some(&'\\')
            && (i == 0 || !chars[i - 1].is_ascii_alphanumeric()))
            || token_path(i);
        if starts {
            while i < chars.len() && !chars[i].is_whitespace() && chars[i] != ')' {
                i += 1;
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// `text` with its paths, placeholders and allowed command and file names taken out.
pub fn plain(text: &str) -> String {
    let mut words = without(&without(&without_paths(text), '{', '}'), '<', '>');
    for allowed in ALLOWED {
        words = words.replace(allowed, "");
    }
    words
}

/// The internal names a message shown to you holds (module docs).
pub fn names_in(message: &str) -> Vec<String> {
    internal_names(&plain(message))
}

/// Whether `line` is laid out in columns through a formatter's widths: it holds a placeholder
/// with a width (`{x:<12}`, `{:>8}`, `{:^w$}`, `{:10}`).
pub fn is_columns(line: &str) -> bool {
    let mut rest = line;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            return false;
        };
        if let Some((_, spec)) = after[..close].split_once(':') {
            // [[fill]align][sign]['#']['0'][width]...: past the fill and the alignment, the
            // sign and the flags, a width is digits or a name followed by `$`.
            let mut chars = spec.chars();
            let spec = match (chars.next(), chars.next()) {
                (Some(_), Some('<' | '^' | '>')) => {
                    &spec[spec.char_indices().nth(2).map_or(spec.len(), |(i, _)| i)..]
                }
                (Some('<' | '^' | '>'), _) => &spec[1..],
                _ => spec,
            };
            let spec = spec.trim_start_matches(['+', '-', '#', '0']);
            let name = spec.split_once('$').is_some_and(|(w, _)| {
                !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            });
            if spec.starts_with(|c: char| c.is_ascii_digit()) || name {
                return true;
            }
        }
        rest = &after[close + 1..];
    }
    false
}

/// The lines of `text` that hold a run of two or more spaces, past their leading indentation;
/// in a line in columns ([`is_columns`]), a run between two placeholders (a gap between
/// columns) doesn't count (module docs).
pub fn space_runs(text: &str) -> Vec<String> {
    text.split('\n')
        .filter(|line| has_loose_run(line))
        .map(str::to_string)
        .collect()
}

/// Whether `line`, past its leading indentation, holds a run of two or more spaces that isn't
/// a gap between two placeholders of a line in columns.
fn has_loose_run(line: &str) -> bool {
    let body = line.trim_start_matches(' ');
    let columns = is_columns(body);
    let mut from = 0;
    while let Some(at) = body[from..].find("  ") {
        let start = from + at;
        let end = body.len() - body[start..].trim_start_matches(' ').len();
        let gap = columns && body[..start].ends_with('}') && body[end..].starts_with('{');
        if !gap {
            return true;
        }
        from = end;
    }
    false
}

/// Panics, naming `what`, when `message` holds an internal name or a run of spaces
/// ([`space_runs`]). A message shown in columns is checked line by line with
/// [`assert_owner_columns`].
#[track_caller]
pub fn assert_owner_words(what: &str, message: &str) {
    let names = names_in(message);
    assert!(names.is_empty(), "{what}: {message:?} names {names:?}");
    let runs = space_runs(message);
    assert!(
        runs.is_empty(),
        "{what}: {message:?} has a run of spaces in {runs:?}"
    );
}

/// [`assert_owner_words`] for a line a formatter laid out in columns, through `format` (the
/// format string it was printed with), which gives its widths ([`is_columns`]): its gaps
/// between columns aren't runs of spaces, but a run inside a column is. So the line, cut at its
/// runs of two or more spaces, has no more pieces than `format` has placeholders, and each
/// piece holds no internal name. Panics when `format` lays out no columns.
#[track_caller]
pub fn assert_owner_columns(what: &str, format: &str, line: &str) {
    assert!(is_columns(format), "{what}: {format:?} lays out no columns");
    let columns = format.matches('{').count() - 2 * format.matches("{{").count();
    let pieces: Vec<&str> = line
        .split("  ")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    assert!(
        pieces.len() <= columns,
        "{what}: {line:?} has a run of spaces inside a column of {format:?}"
    );
    for piece in pieces {
        let names = names_in(piece);
        assert!(names.is_empty(), "{what}: {line:?} names {names:?}");
    }
}
