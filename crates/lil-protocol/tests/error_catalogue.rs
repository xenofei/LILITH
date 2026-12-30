//! Build check 2, the error catalogue (QA-122; PDF-R2, PDF-R9; Appendix M "The build checks"):
//! every code of `codes::ALL` has an Appendix D row, diagnostics metadata, an explanation page and
//! a test that makes it happen, and every Appendix D row has a code.
//!
//! The codes without a page and those no test makes yet are let through only by the
//! `error-catalogue` rows of the allow list (`dev/diagnostics-allow.toml`, PDF-R3), one per file,
//! each held to its count exactly:
//! - `crates/lil-protocol/src/explanations.toml`: the codes it has no page for;
//! - `crates/lil-protocol/src/codes.rs`: the codes it defines that no test makes.
//!
//! The allow list's own reader is `lil-testkit`'s, which depends on `lil-protocol`; this test
//! reads the rows with `toml` instead of taking `lil-testkit` as a dev-dependency, which would
//! make a cycle. The rows' shape is checked by that reader (the event registry's test reads the
//! whole file).
//!
//! Every page also follows Appendix M's five wording rules (PDF-R13), checked part by part by
//! `every_page_follows_the_wording_rules`; [`wording`] holds each rule's check.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use lil_protocol::codes::{self, CodeSpec};
use lil_protocol::codes_meta::{self, FixId};
use lil_protocol::explanations;

const SPEC: &str = "docs/superpowers/specs/2026-10-12-lilith-design.md";
const ALLOW: &str = "dev/diagnostics-allow.toml";
const CHECK: &str = "error-catalogue";
/// Where every code is defined: its row counts the codes no test makes.
const CODES_FILE: &str = "crates/lil-protocol/src/codes.rs";
/// Where the pages are: its row counts the codes without one.
const EXPLANATIONS_FILE: &str = "crates/lil-protocol/src/explanations.toml";
/// This test, which names every code and so is no test that makes one.
const THIS_TEST: &str = "crates/lil-protocol/tests/error_catalogue.rs";
/// The failure-mode table (build check 3): each row's fault, forced in a real core, makes its
/// code, so a row's `code` counts as a test that makes it.
const FAILURE_MODES: &str = "crates/lil-core/tests/failure_modes.toml";
/// Where the "Avoid" words of rule 4 are read from.
const GLOSSARY: &str = "docs/GLOSSARY.md";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn read(rel: &str) -> String {
    let path = root().join(rel);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{} can't be read: {e}", path.display()))
}

/// The lines of the spec's appendix `letter`, from its heading to the next `## ` heading.
fn appendix(spec: &str, letter: &str) -> Vec<String> {
    let heading = format!("## Appendix {letter}. ");
    let mut lines = spec.lines().skip_while(|l| !l.starts_with(&heading));
    let first = lines
        .next()
        .unwrap_or_else(|| panic!("{SPEC} has no `{heading}`"));
    std::iter::once(first)
        .chain(lines.take_while(|l| !l.starts_with("## ")))
        .map(str::to_string)
        .collect()
}

/// The rows of the table that follows the appendix bullet starting `bullet`: each row's cells,
/// trimmed, the header and its rule left out.
fn table_after(lines: &[String], bullet: &str) -> Vec<Vec<String>> {
    let start = lines
        .iter()
        .position(|l| l.starts_with(bullet))
        .unwrap_or_else(|| panic!("{SPEC}: no bullet `{bullet}`"));
    lines[start + 1..]
        .iter()
        .map(|l| l.trim())
        .skip_while(|l| !l.starts_with('|'))
        .take_while(|l| l.starts_with('|'))
        .skip(2)
        .map(|l| {
            // Only the last column holds escaped pipes (`\|`); the cells read are before it.
            l.trim_matches('|')
                .split(" | ")
                .map(|c| c.trim().to_string())
                .collect()
        })
        .collect()
}

/// The `` `quoted` `` words of `text`, in order.
fn backticked(text: &str) -> Vec<String> {
    text.split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_string)
        .collect()
}

/// One row of Appendix D's error-code table.
struct DRow {
    code: String,
    category: String,
    retry: String,
    provisional: bool,
}

/// Appendix D's error-code table (QA-003–005).
fn appendix_d() -> Vec<DRow> {
    let d = appendix(&read(SPEC), "D");
    let rows: Vec<DRow> = table_after(&d, "- **Error codes**")
        .into_iter()
        .map(|cells| {
            let cell = |i: usize| {
                let words = backticked(&cells[i]);
                assert_eq!(words.len(), 1, "Appendix D row {cells:?}, cell {i}");
                words[0].clone()
            };
            DRow {
                code: cell(0),
                category: cell(1),
                retry: cell(2),
                provisional: cells[3].contains("*provisional*"),
            }
        })
        .collect();
    assert!(
        rows.len() > 100,
        "Appendix D's code table read as {} rows",
        rows.len()
    );
    rows
}

/// The wire string of a serde enum value.
fn wire(value: impl serde::Serialize) -> String {
    serde_json::to_value(value)
        .unwrap()
        .as_str()
        .unwrap()
        .to_string()
}

/// The codes Appendix M's metadata bullet `- `<field>: bool`…` says are `true`.
fn appendix_m_true_for(field: &str) -> BTreeSet<String> {
    let m = appendix(&read(SPEC), "M");
    let bullet = format!("- `{field}: bool`");
    let line = m
        .iter()
        .map(|l| l.trim())
        .find(|l| l.starts_with(&bullet))
        .unwrap_or_else(|| panic!("Appendix M has no bullet {bullet}"));
    let (_, list) = line
        .split_once("`true` for ")
        .unwrap_or_else(|| panic!("Appendix M's {bullet} names no codes"));
    backticked(list).into_iter().collect()
}

/// One `error-catalogue` row of the allow list.
#[derive(Debug)]
struct Row {
    count: usize,
    reason: String,
}

/// The `error-catalogue` rows of an allow list's text, by file. Refuses a row without a string
/// `file`, `plan` or `reason` or a whole-number `count`, a `plan` that doesn't start `plan `, and
/// a second row for one file.
fn allow_rows(text: &str) -> Result<BTreeMap<String, Row>, String> {
    let table: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
    let rows = match table.get("allow") {
        None => return Ok(BTreeMap::new()),
        Some(rows) => rows.as_array().ok_or("`allow` is not an array of tables")?,
    };
    let mut out = BTreeMap::new();
    for (i, row) in rows.iter().enumerate() {
        let row = row.as_table().ok_or(format!("row {i} is not a table"))?;
        if row.get("check").and_then(toml::Value::as_str) != Some(CHECK) {
            continue;
        }
        let text = |key: &str| {
            row.get(key)
                .and_then(toml::Value::as_str)
                .map(str::to_string)
                .ok_or(format!("{CHECK} row {i}: `{key}` must be a string"))
        };
        let (file, plan, reason) = (text("file")?, text("plan")?, text("reason")?);
        if !plan.starts_with("plan ") {
            return Err(format!(
                "{CHECK} row {i} ({file}): `plan` {plan:?} must name a plan (`plan DF Task <n>`, \
                 `plan <id>`)"
            ));
        }
        let count = row
            .get("count")
            .and_then(toml::Value::as_integer)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or(format!(
                "{CHECK} row {i} ({file}): `count` must be a whole number"
            ))?;
        if out.contains_key(&file) {
            return Err(format!("{CHECK} row {i}: a second row for {file}"));
        }
        out.insert(file, Row { count, reason });
    }
    Ok(out)
}

/// The error catalogue's rows of the workspace's allow list, by file.
fn allowed() -> BTreeMap<String, Row> {
    allow_rows(&read(ALLOW)).unwrap_or_else(|e| panic!("{ALLOW}: {e}"))
}

/// Holds the `found` codes of `file` (`what`: what they lack) to its allow-list row exactly
/// (PDF-R3): more than it allows fails, fewer fails (lower the row in the same change), and a
/// row for a file the check doesn't count matches nothing.
fn holds_to_its_row(file: &str, found: &[&str], what: &str) {
    let rows = allowed();
    for other in rows.keys() {
        assert!(
            other == CODES_FILE || other == EXPLANATIONS_FILE,
            "{other}: its {CHECK} row in {ALLOW} matches nothing; the check counts only \
             {CODES_FILE} and {EXPLANATIONS_FILE}: remove the row"
        );
    }
    let n = found.len();
    let message = match rows.get(file).map(|r| r.count) {
        None if n == 0 => return,
        None => format!("{file}: {n} code(s) {what}, and {ALLOW} lets none through"),
        Some(a) if n > a => {
            format!("{file}: {n} code(s) {what}, more than the {a} its row in {ALLOW} allows")
        }
        Some(a) if n == 0 => format!(
            "{file}: its {CHECK} row in {ALLOW} allows {a} code(s) and matches nothing: \
             remove the row"
        ),
        Some(a) if n < a => format!(
            "{file}: {n} code(s) {what}, fewer than the {a} its row in {ALLOW} allows: lower \
             the row in this change"
        ),
        Some(_) => return,
    };
    panic!("{message}\n{}", found.join("\n"));
}

/// Each code's constant name in `codes.rs`, by code.
fn constants() -> BTreeMap<String, String> {
    let text = read(CODES_FILE);
    let mut out = BTreeMap::new();
    for (at, _) in text.match_indices("pub const ") {
        let rest = &text[at + "pub const ".len()..];
        let Some((name, rest)) = rest.split_once(':') else {
            continue;
        };
        if !rest.trim_start().starts_with("CodeSpec") {
            continue;
        }
        let code = rest.split('"').nth(1).expect("a code's string");
        out.insert(code.to_string(), name.trim().to_string());
    }
    out
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.expect("a folder entry").path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn relative(path: &Path) -> String {
    let root = root().canonicalize().unwrap();
    let path = path.canonicalize().unwrap();
    path.strip_prefix(&root)
        .unwrap()
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// The `#[cfg(test)]` modules of a source file: the text of each inline one (from the attribute
/// to the `}` that closes it at the `mod` line's indentation, rustfmt's layout), and the file of
/// each declared out of line (`mod tests;` is `tests.rs` beside a `mod.rs`, `lib.rs` or
/// `main.rs`, else in the folder named after the file).
fn test_modules(path: &Path, text: &str) -> (Vec<String>, Vec<PathBuf>) {
    let lines: Vec<&str> = text.lines().collect();
    let parent = path.parent().unwrap();
    let base = match path.file_stem().and_then(|s| s.to_str()) {
        Some("mod" | "lib" | "main") => parent.to_path_buf(),
        Some(stem) => parent.join(stem),
        None => parent.to_path_buf(),
    };
    let (mut inline, mut files) = (Vec::new(), Vec::new());
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim() != "#[cfg(test)]" {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < lines.len() {
            let l = lines[j].trim();
            if l.is_empty() || l.starts_with("#[") || l.starts_with("//") {
                j += 1;
            } else {
                break;
            }
        }
        let Some(line) = lines.get(j) else { break };
        let decl = line.trim();
        let decl = decl
            .strip_prefix("pub(crate) ")
            .or_else(|| decl.strip_prefix("pub "))
            .unwrap_or(decl);
        if let Some(name) = decl.strip_prefix("mod ").and_then(|r| r.strip_suffix(';')) {
            let name = name.trim();
            files.push(base.join(format!("{name}.rs")));
            files.push(base.join(name).join("mod.rs"));
        } else if decl.starts_with("mod ") && decl.ends_with('{') {
            let close = format!("{}}}", &line[..line.len() - line.trim_start().len()]);
            let end = lines[j + 1..]
                .iter()
                .position(|l| *l == close)
                .map(|k| j + 1 + k)
                .unwrap_or_else(|| {
                    panic!(
                        "{}:{}: no `{close}` closes this #[cfg(test)] module at its indentation",
                        path.display(),
                        i + 1
                    )
                });
            inline.push(lines[i..=end].join("\n"));
            i = end;
        }
        i += 1;
    }
    (inline, files.into_iter().filter(|f| f.is_file()).collect())
}

/// The workspace's test text, by file: every `.rs` file under `crates/*/tests/`, and every
/// `#[cfg(test)]` module under `crates/*/src/` (inline, or the whole file of one declared out of
/// line, such as a `tests.rs`). This test and `codes.rs`'s own table test are left out.
fn test_texts() -> Vec<(String, String)> {
    let crates = root().join("crates");
    let mut out = Vec::new();
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&crates)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    for dir in dirs {
        let mut tests = Vec::new();
        rust_files(&dir.join("tests"), &mut tests);
        for path in tests {
            let rel = relative(&path);
            if rel != THIS_TEST {
                out.push((rel, std::fs::read_to_string(&path).unwrap()));
            }
        }
        let mut sources = Vec::new();
        rust_files(&dir.join("src"), &mut sources);
        for path in sources {
            let rel = relative(&path);
            if rel == CODES_FILE {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let (inline, files) = test_modules(&path, &text);
            for module in inline {
                out.push((rel.clone(), module));
            }
            for file in files {
                out.push((relative(&file), std::fs::read_to_string(&file).unwrap()));
            }
        }
    }
    out
}

/// `word` appears in `text` as a whole identifier.
fn has_identifier(text: &str, word: &str) -> bool {
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(word).any(|(at, _)| {
        !text[..at].chars().next_back().is_some_and(ident)
            && !text[at + word.len()..].chars().next().is_some_and(ident)
    })
}

#[test] // spec: QA-122, QA-003
fn every_code_is_in_appendix_d() {
    let rows = appendix_d();
    let mut wrong = Vec::new();
    for spec in codes::ALL {
        let Some(row) = rows.iter().find(|r| r.code == spec.code) else {
            wrong.push(format!("{}: no Appendix D row", spec.code));
            continue;
        };
        let have = (wire(spec.category), wire(spec.retry), spec.provisional);
        let want = (row.category.clone(), row.retry.clone(), row.provisional);
        if have != want {
            wrong.push(format!(
                "{}: (category, retry, provisional) {have:?}, Appendix D says {want:?}",
                spec.code
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test] // spec: QA-122, QA-003
fn every_appendix_d_row_has_a_code() {
    let all: BTreeSet<&str> = codes::ALL.iter().map(|s| s.code).collect();
    let mut seen = BTreeSet::new();
    let mut wrong = Vec::new();
    for row in appendix_d() {
        if !all.contains(row.code.as_str()) {
            wrong.push(format!(
                "{}: an Appendix D row with no code in codes::ALL",
                row.code
            ));
        }
        if !seen.insert(row.code.clone()) {
            wrong.push(format!("{}: a second Appendix D row", row.code));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test] // spec: QA-122, QA-106, QA-113, QA-115, QA-118
fn every_code_has_meta() {
    let metas: Vec<&str> = codes_meta::META.iter().map(|(s, _)| s.code).collect();
    let all: Vec<&str> = codes::ALL.iter().map(|s| s.code).collect();
    assert_eq!(
        metas, all,
        "codes_meta::META holds one row per code, in codes::ALL's order"
    );
    for spec in codes::ALL {
        let meta = codes_meta::meta(spec.code).unwrap();
        for caused in meta.causes {
            assert!(
                all.contains(caused),
                "{}: causes {caused}, which is no code",
                spec.code
            );
        }
        if meta.imminent_loss {
            // Only a finding that needs you notifies (QA-115).
            assert!(
                meta.needs_you,
                "{}: imminent loss that doesn't need you",
                spec.code
            );
        }
    }
    assert!(codes_meta::meta("no.such_code").is_none());
    // Qt and QML warnings never notify (QA-118).
    assert!(
        !codes_meta::meta(codes::UI_QT_WARNING.code)
            .unwrap()
            .needs_you
    );

    // Appendix M names the background failures, the codes an app reports and the imminent
    // losses.
    let flagged = |f: fn(&codes_meta::CodeMeta) -> bool| -> BTreeSet<String> {
        codes_meta::META
            .iter()
            .filter(|(_, m)| f(m))
            .map(|(s, _)| s.code.to_string())
            .collect()
    };
    assert_eq!(flagged(|m| m.background), appendix_m_true_for("background"));
    assert_eq!(flagged(|m| m.app), appendix_m_true_for("app"));
    assert_eq!(
        flagged(|m| m.imminent_loss),
        appendix_m_true_for("imminent_loss")
    );
}

/// `FixId` names exactly the fixes of Appendix M's table, in its order.
#[test] // spec: QA-112
fn fix_ids_are_appendix_m_fixes() {
    let m = appendix(&read(SPEC), "M");
    let want: Vec<String> = table_after(&m, "- **Fixes**")
        .iter()
        .flat_map(|cells| backticked(&cells[0]))
        .collect();
    let have: Vec<&str> = FixId::ALL.iter().map(|f| f.id()).collect();
    assert_eq!(have, want);
}

#[test] // spec: QA-122, QA-111
fn every_code_has_an_explanation() {
    let all: BTreeSet<&str> = codes::ALL.iter().map(|s| s.code).collect();
    for code in explanations::all().keys() {
        assert!(
            all.contains(code.as_str()),
            "a page for {code}, which is no code"
        );
    }
    let missing: Vec<&str> = codes::ALL
        .iter()
        .map(|s| s.code)
        .filter(|c| explanations::page(c).is_none())
        .collect();
    holds_to_its_row(EXPLANATIONS_FILE, &missing, "without an explanation page");
}

#[test] // spec: QA-111
fn a_page_is_a_table_named_by_its_code() {
    let pages = explanations::pages(
        "[\"store.busy\"]\nhappened = \"A.\"\nmatters = \"B.\"\ntodo = \"Wait.\"\n",
    )
    .unwrap();
    let page = &pages["store.busy"];
    assert_eq!(
        (
            page.happened.as_str(),
            page.matters.as_str(),
            page.todo.as_str()
        ),
        ("A.", "B.", "Wait.")
    );
    assert!(
        explanations::pages("[\"store.busy\"]\nhappened = \"A.\"\nmatters = \"B.\"\n").is_err()
    );
    assert!(
        explanations::pages(
            "[\"store.busy\"]\nhappened = \"A.\"\nmatters = \"B.\"\ntodo = \"C.\"\nmore = \"D.\"\n"
        )
        .is_err()
    );
}

/// Appendix M's wording rules for explanation pages (QA-111; PDF-R13), one check per rule. Each
/// check takes one part of a page (`happened`, `matters` or `todo`) and returns what breaks the
/// rule, empty when nothing does.
mod wording {
    use std::collections::BTreeSet;

    /// The one `todo` that doesn't start with a verb (rule 3).
    pub const RECOVERS: &str = "Nothing to do: the suite recovers by itself.";
    /// Rule 1: at most this many sentences in a part, and at least one.
    pub const MAX_SENTENCES: usize = 3;
    /// Rule 1: at most this many words in a sentence.
    pub const MAX_WORDS: usize = 25;
    /// Rule 3: the verbs a `todo` may start with, compared with its first word. A page that
    /// starts with another verb adds it here.
    pub const TODO_VERBS: &[&str] = &[
        "Add", "Answer", "Change", "Choose", "Close", "Compare", "Connect", "Copy", "Correct",
        "Do", "Enter", "Follow", "Free", "Install", "Keep", "Leave", "Look", "Make", "Move",
        "Name", "Open", "Point", "Put", "Raise", "Read", "Register", "Remove", "Reopen", "Repair",
        "Restart", "Restore", "Retry", "Save", "Say", "Send", "Set", "Show", "Sign", "Start",
        "Take", "Try", "Update", "Use", "Wait",
    ];
    /// Rule 4: the glossary's Avoid list names what new text must not call a term, so an Avoid
    /// word in its own ordinary sense is fine. These are the ones the pages use that way: (word or
    /// phrase, the term(s) it is avoided for, the sense the pages use). Every other Avoid word is
    /// refused, and an entry no page uses is refused too.
    /// "open" is listed only as the verb's phrases and forms the pages use, so "stays open" or
    /// "is open" (a finding's state) is still refused.
    pub const OWN_SENSE: &[(&str, &str, &str)] = &[
        ("charged", "Reservation", "a provider billing for paid work"),
        ("file", "Asset", "a file on disk"),
        ("folder", "Collection, Browser source", "a folder on disk"),
        (
            "lock",
            "Seal, Claim, GPU lease, Checkout lease",
            "Git's own lock on a repository, or a lock in an asset's manifest, which the \
             glossary's Secured work names as one kind of it",
        ),
        ("log", "Step ledger, Journal", "a program's log file"),
        (
            "memory",
            "Memory file",
            "a computer's memory: RAM or GPU memory",
        ),
        (
            "model",
            "Engine A / B / C",
            "the model files an engine loads",
        ),
        (
            "open a",
            "Finding states",
            "the verb: opening an app, a panel, a file, a database or a workspace",
        ),
        (
            "open it",
            "Finding states",
            "the verb: opening an app, a panel, a file, a database or a workspace",
        ),
        (
            "open its",
            "Finding states",
            "the verb: opening an app, a panel, a file, a database or a workspace",
        ),
        (
            "open the",
            "Finding states",
            "the verb: opening an app, a panel, a file, a database or a workspace",
        ),
        (
            "open this",
            "Finding states",
            "the verb: opening an app, a panel, a file, a database or a workspace",
        ),
        (
            "opened",
            "Finding states",
            "the verb: opening an app, a panel, a file, a database or a workspace",
        ),
        (
            "opens",
            "Finding states",
            "the verb: opening an app, a panel, a file, a database or a workspace",
        ),
        ("path", "Path guard, Route", "where a file is on disk"),
        (
            "paused",
            "Restart hold",
            "GPU work paused by you or by the fullscreen auto-pause (Pause GPU work)",
        ),
        ("ran", "Job, Candidate run", "the verb, in \"ran out of\""),
        (
            "restore",
            "Restore (from a backup)",
            "the trash's own Restore, or a restore from a backup, which the page then says in full",
        ),
        (
            "run a program",
            "Job, Candidate run",
            "the verb: a program started on the PC",
        ),
        (
            "run the check again",
            "Job, Diagnostics check",
            "the label of the fix that runs a diagnostics check again",
        ),
        (
            "running",
            "Job, Candidate run",
            "the verb: a job or a program at work",
        ),
        (
            "stopped",
            "Pause GPU work, Stop record",
            "a program that stopped answering or ended",
        ),
    ];
    /// Rule 5: words that make light of a problem, as whole words.
    pub const SOFTENERS: &[&str] = &["simply", "just"];
    /// Rule 5: phrases that blame you, anywhere in a part.
    pub const BLAME: &[&str] = &[
        "you broke",
        "your fault",
        "you forgot",
        "you should have",
        "you failed to",
        "you made a mistake",
        "you messed up",
        "you didn't",
        "you did not",
        "your mistake",
        "you shouldn't have",
        "you caused",
        "because of you",
    ];
    /// Rule 2: the words with a capital after a small letter that are product names or units,
    /// not identifiers.
    pub const PRODUCT_NAMES: &[&str] = &["ComfyUI", "GiB", "MiB", "PyTorch", "ReFS"];
    /// Rule 2: the hyphenated words the pages use, which are English, not ids.
    pub const COMPOUNDS: &[&str] = &[
        "cloud-only",
        "half-written",
        "read-only",
        "sign-in",
        "sign-off",
        "sign-offs",
        "auto-pause",
    ];
    /// Rule 4: the forms of Avoid words that [`matches`] can't make from a word's endings.
    const IRREGULAR: &[(&str, &str)] = &[
        ("hold", "held"),
        ("run", "ran"),
        ("freeze", "froze"),
        ("freeze", "frozen"),
    ];

    /// The sentences of a part, trimmed. A sentence ends at `.`, `!` or `?` followed by white
    /// space or the end of the part; text after the last end is a sentence too (rule 1 reports
    /// it). Rule 2 refuses a `.` followed by anything but white space (save between two digits,
    /// as in "2.38"), so an abbreviation such as "e.g." can't cut a sentence short.
    pub fn sentences(part: &str) -> Vec<&str> {
        let mut out = Vec::new();
        let mut start = 0;
        let mut chars = part.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            let ends = matches!(c, '.' | '!' | '?')
                && chars.peek().is_none_or(|(_, next)| next.is_whitespace());
            if ends {
                out.push(part[start..at + c.len_utf8()].trim());
                start = at + c.len_utf8();
            }
        }
        let rest = part[start..].trim();
        if !rest.is_empty() {
            out.push(rest);
        }
        out
    }

    /// Rule 1: 1 to 3 sentences, each of at most 25 words (split at white space), the last one
    /// ended.
    pub fn length(part: &str) -> Vec<String> {
        let found = sentences(part);
        let mut out = Vec::new();
        if found.is_empty() || found.len() > MAX_SENTENCES {
            out.push(format!(
                "{} sentence(s), not 1 to {MAX_SENTENCES}",
                found.len()
            ));
        }
        for sentence in &found {
            let words = sentence.split_whitespace().count();
            if words > MAX_WORDS {
                out.push(format!(
                    "{words} words, more than {MAX_WORDS}: \"{sentence}\""
                ));
            }
        }
        if !part.trim_end().ends_with(['.', '?', '!']) {
            out.push("its last sentence doesn't end".to_string());
        }
        out
    }

    /// Rule 2: nothing shaped like a code (`store.busy`), a file name (`.toml`), a path (`/`,
    /// `\`), an identifier (`snake_case`, `a::b`, `CamelCase` but for [`PRODUCT_NAMES`]), an id
    /// (`kebab-case` but for [`COMPOUNDS`], a finding's `F-` and 6 hex digits) or quoted code
    /// (backticks). A `.` is allowed only before white space or the end, or between two digits.
    pub fn internal_names(part: &str) -> Vec<String> {
        let mut out = Vec::new();
        for (c, what) in [
            ('`', "a backtick"),
            ('/', "a slash"),
            ('\\', "a backslash"),
            ('_', "an underscore"),
        ] {
            if part.contains(c) {
                out.push(format!("{what} (code, a path or an identifier)"));
            }
        }
        if part.contains("::") {
            out.push("`::` (an identifier)".to_string());
        }
        let chars: Vec<char> = part.chars().collect();
        for (i, c) in chars.iter().enumerate() {
            if *c != '.' {
                continue;
            }
            let (before, after) = (i.checked_sub(1).map(|j| chars[j]), chars.get(i + 1));
            let ends = after.is_none_or(|a| a.is_whitespace());
            let number = before.is_some_and(|b| b.is_ascii_digit())
                && after.is_some_and(|a| a.is_ascii_digit());
            if !ends && !number {
                let shown: String = chars[i.saturating_sub(12)..(i + 12).min(chars.len())]
                    .iter()
                    .collect();
                out.push(format!(
                    "a `.` inside a word (a code, a file name or an abbreviation): \"{shown}\""
                ));
            }
        }
        let words = part
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .map(|w| w.trim_matches('-'))
            .filter(|w| !w.is_empty());
        for word in words {
            let finding = word
                .strip_prefix("F-")
                .is_some_and(|h| h.len() == 6 && h.chars().all(|c| c.is_ascii_hexdigit()));
            let camel = word
                .as_bytes()
                .windows(2)
                .any(|p| p[0].is_ascii_lowercase() && p[1].is_ascii_uppercase());
            if finding {
                out.push(format!("a finding id: \"{word}\""));
            } else if word.contains('-') && !COMPOUNDS.contains(&word) {
                out.push(format!(
                    "a hyphenated id, not a listed English compound: \"{word}\""
                ));
            } else if camel && !PRODUCT_NAMES.contains(&word) {
                out.push(format!(
                    "a CamelCase identifier, not a listed product name: \"{word}\""
                ));
            }
        }
        out
    }

    /// Rule 3: `todo` is [`RECOVERS`] or starts with one of [`TODO_VERBS`].
    pub fn starts_with_a_verb(todo: &str) -> Vec<String> {
        if todo == RECOVERS {
            return Vec::new();
        }
        let first = todo
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_end_matches([',', ':', ';']);
        if TODO_VERBS.contains(&first) {
            Vec::new()
        } else {
            vec![format!(
                "starts with {first:?}, which is not one of the verbs a `todo` starts with \
                 (TODO_VERBS), and it is not \"{RECOVERS}\""
            )]
        }
    }

    /// A glossary's terms and "Avoid" words (rule 4), lowercased.
    pub struct Glossary {
        /// Every term's name, its qualifier in parentheses left out, so the term's own name is
        /// never one of its Avoid words: "Spending cap" may be written though "cap" alone may
        /// not. A name in backticks is code and isn't one.
        pub terms: Vec<String>,
        /// Every name of every row's Avoid column, its note in parentheses left out, split at `,`
        /// and `/` ("open/closed" is "open" and "closed").
        pub avoid: BTreeSet<String>,
    }

    /// `text` without what is in parentheses.
    fn without_parentheses(text: &str) -> String {
        let mut depth = 0usize;
        let mut out = String::new();
        for c in text.chars() {
            match c {
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                _ if depth == 0 => out.push(c),
                _ => {}
            }
        }
        out
    }

    /// The terms and Avoid words of a glossary's text: the rows of every table whose header
    /// has the columns `Term` and `Avoid`.
    pub fn glossary(text: &str) -> Glossary {
        let mut terms = BTreeSet::new();
        let mut avoid = BTreeSet::new();
        let mut columns: Option<(usize, usize)> = None;
        for line in text.lines() {
            let line = line.trim();
            if !line.starts_with('|') {
                columns = None;
                continue;
            }
            let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
            if let (Some(t), Some(a)) = (
                cells.iter().position(|c| *c == "Term"),
                cells.iter().position(|c| *c == "Avoid"),
            ) {
                columns = Some((t, a));
                continue;
            }
            let Some((t, a)) = columns else { continue };
            if cells.iter().all(|c| c.chars().all(|ch| ch == '-')) {
                continue;
            }
            for name in without_parentheses(cells[t]).split([',', '/']) {
                let name = name.trim().replace('"', "");
                if !name.is_empty() && !name.starts_with('`') {
                    terms.insert(name.to_ascii_lowercase());
                }
            }
            for word in without_parentheses(cells[a]).split([',', '/']) {
                let word = word.trim().trim_matches('`').trim();
                if !word.is_empty() {
                    avoid.insert(word.to_ascii_lowercase());
                }
            }
        }
        let terms: Vec<String> = terms.into_iter().collect();
        Glossary { terms, avoid }
    }

    /// A word character: an ASCII letter or digit, or a hyphen (so "re-open" is one word).
    fn word_char(c: u8) -> bool {
        c.is_ascii_alphanumeric() || c == b'-'
    }

    /// The phrase exactly.
    const BARE: &[&str] = &[""];
    /// A noun's plural.
    const PLURAL: &[&str] = &["es", "s", ""];
    /// A word's simple forms: its plural or third person, its past and its `-ing`.
    const ENDINGS: &[&str] = &["ing", "es", "ed", "s", "d", ""];

    /// Where `phrase` stands as whole words in `text` (both lowercased), as byte ranges, with one
    /// of `endings` after it counted as part of it.
    fn whole(text: &str, phrase: &str, endings: &[&str]) -> Vec<(usize, usize)> {
        let bytes = text.as_bytes();
        let free = |at: usize| at >= bytes.len() || !word_char(bytes[at]);
        text.match_indices(phrase)
            .filter(|(at, _)| *at == 0 || !word_char(bytes[at - 1]))
            .filter_map(|(at, _)| {
                let end = at + phrase.len();
                endings
                    .iter()
                    .find(|e| text[end..].starts_with(**e) && free(end + e.len()))
                    .map(|e| (at, end + e.len()))
            })
            .collect()
    }

    /// Where `word` (lowercased) stands in `text` in any of its forms. A phrase of several words
    /// takes a plural on its last word. A single word takes [`ENDINGS`], `-ing` and `-ed` with
    /// its final `e` dropped or its last consonant doubled ("storing", "logged"), and the forms
    /// [`IRREGULAR`] gives ("held").
    fn matches(text: &str, word: &str) -> Vec<(usize, usize)> {
        if word.contains(' ') {
            return whole(text, word, PLURAL);
        }
        let mut found = whole(text, word, ENDINGS);
        let mut stems = Vec::new();
        if let Some(stem) = word.strip_suffix('e') {
            stems.push(stem.to_string());
        }
        if let Some(last) = word.chars().last().filter(|c| !"aeiouwxy".contains(*c)) {
            stems.push(format!("{word}{last}"));
        }
        for stem in &stems {
            found.extend(whole(text, stem, &["ing", "ed"]));
        }
        for (_, form) in IRREGULAR.iter().filter(|(base, _)| *base == word) {
            found.extend(whole(text, form, BARE));
        }
        found
    }

    /// Where the glossary's term names (and their plurals) stand in `text` (lowercased).
    fn terms_in(text: &str, glossary: &Glossary) -> Vec<(usize, usize)> {
        glossary
            .terms
            .iter()
            .flat_map(|term| whole(text, term, PLURAL))
            .collect()
    }

    /// Whether `range` lies wholly inside one of `ranges`.
    fn inside(range: &(usize, usize), ranges: &[(usize, usize)]) -> bool {
        ranges.iter().any(|(f, t)| *f <= range.0 && range.1 <= *t)
    }

    /// Rule 4: none of the glossary's Avoid words, in any of their forms ([`matches`]), ignoring
    /// case. A match is excused only when it lies wholly inside a term's name (or its plural) or
    /// an [`OWN_SENSE`] entry: "cap" in "spending cap", "folder" on its own. A match around them
    /// is not: "foreign job" around the term "job", "smart folder" around "folder".
    pub fn avoid_words(part: &str, glossary: &Glossary) -> Vec<String> {
        let text = part.to_ascii_lowercase();
        let mut excusing = terms_in(&text, glossary);
        excusing.extend(
            OWN_SENSE
                .iter()
                .flat_map(|(word, _, _)| matches(&text, word)),
        );
        glossary
            .avoid
            .iter()
            .filter(|word| !matches(&text, word).iter().all(|m| inside(m, &excusing)))
            .map(|word| format!("\"{word}\", a glossary Avoid word"))
            .collect()
    }

    /// Whether `part` holds `word` in one of its forms ([`matches`]) outside the glossary's terms.
    pub fn uses(part: &str, word: &str, glossary: &Glossary) -> bool {
        let text = part.to_ascii_lowercase();
        let terms = terms_in(&text, glossary);
        matches(&text, word).iter().any(|m| !inside(m, &terms))
    }

    /// Whether `phrase` holds `word` in one of its forms ([`matches`]).
    pub fn holds(phrase: &str, word: &str) -> bool {
        !matches(&phrase.to_ascii_lowercase(), word).is_empty()
    }

    /// Rule 5: no blame, no "simply" or "just", and (calm) no exclamation mark.
    pub fn calm(part: &str) -> Vec<String> {
        let text = part.to_ascii_lowercase();
        let mut out: Vec<String> = SOFTENERS
            .iter()
            .filter(|w| !whole(&text, w, BARE).is_empty())
            .map(|w| format!("\"{w}\""))
            .collect();
        out.extend(
            BLAME
                .iter()
                .filter(|p| text.contains(*p))
                .map(|p| format!("blame: \"{p}\"")),
        );
        if part.contains('!') {
            out.push("an exclamation mark".to_string());
        }
        out
    }
}

#[test] // spec: QA-111
fn every_page_follows_the_wording_rules() {
    let glossary = wording::glossary(&read(GLOSSARY));
    assert!(
        glossary.avoid.len() > 100 && glossary.terms.len() > 100,
        "{GLOSSARY} read as {} terms and {} Avoid words",
        glossary.terms.len(),
        glossary.avoid.len()
    );
    let mut broken = Vec::new();
    for spec in codes::ALL {
        let Some(page) = explanations::page(spec.code) else {
            continue; // every_code_has_an_explanation counts it
        };
        for (part, text) in [
            ("happened", &page.happened),
            ("matters", &page.matters),
            ("todo", &page.todo),
        ] {
            let mut rules = vec![
                (
                    "rule 1 (1 to 3 sentences of at most 25 words)",
                    wording::length(text),
                ),
                (
                    "rule 2 (no code names, file paths or internal names)",
                    wording::internal_names(text),
                ),
                (
                    "rule 4 (none of the glossary's Avoid words)",
                    wording::avoid_words(text, &glossary),
                ),
                (
                    "rule 5 (no blame, no \"simply\" or \"just\")",
                    wording::calm(text),
                ),
            ];
            if part == "todo" {
                rules.push((
                    "rule 3 (`todo` starts with a verb)",
                    wording::starts_with_a_verb(text),
                ));
            }
            for (rule, problems) in rules {
                for problem in problems {
                    broken.push(format!("{} {part}: {rule}: {problem}", spec.code));
                }
            }
        }
    }
    for (entry, _, _) in wording::OWN_SENSE {
        if !glossary
            .avoid
            .iter()
            .any(|word| wording::holds(entry, word))
        {
            broken.push(format!(
                "own-sense entry \"{entry}\": holds no glossary Avoid word"
            ));
        }
        let used = codes::ALL
            .iter()
            .filter_map(|spec| explanations::page(spec.code))
            .any(|page| {
                [&page.happened, &page.matters, &page.todo]
                    .iter()
                    .any(|t| wording::uses(t, entry, &glossary))
            });
        if !used {
            broken.push(format!("own-sense entry \"{entry}\": no page uses it"));
        }
    }
    assert!(
        broken.is_empty(),
        "{} wording problem(s) in {EXPLANATIONS_FILE}:\n{}",
        broken.len(),
        broken.join("\n")
    );
}

#[test]
fn the_wording_rules_catch_what_they_forbid() {
    use wording::*;

    assert_eq!(sentences("A b. C d? E"), ["A b.", "C d?", "E"]);
    assert_eq!(sentences("Git 2.38 is old."), ["Git 2.38 is old."]);

    // Rule 1.
    assert!(length("One. Two. Three.").is_empty());
    assert!(!length("One. Two. Three. Four.").is_empty());
    assert!(!length("").is_empty());
    assert!(!length("No end").is_empty());
    let long = format!("{}.", vec!["word"; MAX_WORDS + 1].join(" "));
    assert!(!length(&long).is_empty());
    assert!(length(&format!("{}.", vec!["word"; MAX_WORDS].join(" "))).is_empty());

    // Rule 2.
    for bad in [
        "See store.busy now.",
        "Open a/b.",
        "Open a\\b.",
        "Edit suite.toml.",
        "Set snake_case.",
        "Use `x`.",
        "Call a::b.",
        "Open it, e.g. now.",
        "See DiskFull now.",
        "See storeBusy now.",
        "Run error-catalogue.",
        "Open F-1a2b3c.",
    ] {
        assert!(!internal_names(bad).is_empty(), "{bad}");
    }
    assert!(internal_names("Install Git 2.38 or later. Then wait.").is_empty());
    assert!(internal_names("ComfyUI's PyTorch is read-only.").is_empty());

    // Rule 3.
    assert!(starts_with_a_verb(RECOVERS).is_empty());
    assert!(starts_with_a_verb("Wait, then try again.").is_empty());
    assert!(!starts_with_a_verb("The suite waits.").is_empty());
    assert!(!starts_with_a_verb("Nothing to do.").is_empty());

    // Rule 4: Avoid words as whole words, any case; a term's own name stands.
    let g = glossary(
        "| Term | Meaning | Avoid | Defined in |\n|---|---|---|---|\n\
         | Spending cap | m | budget, limit | X |\n\
         | Work limits | m | budget (the money limit), cap | X |\n\
         | Job | m | task (unless it is a director task), run | X |\n\
         | `store` (module) | m | storage | X |\n\
         | Collection | m | album, folder | X |\n\
         | Saved search | m | smart folder, view | X |\n\
         | Core | m | server, daemon | X |\n\
         | Diagnostics check | m | check (alone), health check | X |\n\
         | Seal | m | freeze, commit | X |\n\
         | Claim | m | hold | X |\n\
         | Engine | m | foreign job | X |\n\
         | Finding states | m | open/closed (alone) | X |\n\nNot a table.\n| a | b |\n",
    );
    assert!(g.avoid.contains("cap") && g.avoid.contains("task"));
    assert!(!g.avoid.contains("unless it is a director task"));
    assert!(
        g.avoid.contains("open") && g.avoid.contains("closed"),
        "split at /"
    );
    assert!(
        !g.terms.contains(&"store".to_string()),
        "a term in backticks is code"
    );
    assert!(avoid_words("Raise the spending cap.", &g).is_empty());
    assert!(avoid_words("Raise your spending caps.", &g).is_empty());
    assert!(!avoid_words("Raise the cap.", &g).is_empty());
    assert!(!avoid_words("Over Budget.", &g).is_empty());
    assert!(!avoid_words("The task's end.", &g).is_empty());
    assert!(avoid_words("A capable tasker.", &g).is_empty());
    assert!(
        avoid_words("The jobs ended.", &g).is_empty(),
        "a term's plural"
    );
    // Plurals and verb forms are Avoid words too; a phrase holding a term's name is matched
    // around it.
    for bad in [
        "Raise the caps.",
        "The job runs.",
        "The tasks ran.",
        "It was held.",
        "It was committed.",
        "Freezing it.",
        "It froze.",
        "A foreign job ended.",
        "The finding is closed.",
        "The finding stays open.",
        "It is still open.",
    ] {
        assert!(!avoid_words(bad, &g).is_empty(), "{bad}");
    }
    // An own-sense word passes; an Avoid entry around it, and every other Avoid word, doesn't.
    assert!(avoid_words("Open the folder.", &g).is_empty());
    assert!(avoid_words("Open it; nothing was opened.", &g).is_empty());
    assert!(avoid_words("Choose Run the check again.", &g).is_empty());
    for bad in [
        "Open the smart folder.",
        "Open the album.",
        "The server stopped.",
        "The check ended.",
        "Run a health check.",
        "The run ended.",
    ] {
        assert!(!avoid_words(bad, &g).is_empty(), "{bad}");
    }

    // Rule 5.
    assert!(calm("Wait, then try again.").is_empty());
    for bad in [
        "Just wait.",
        "Simply retry.",
        "You forgot it.",
        "You didn't save it.",
        "It was your mistake.",
        "Wait!",
    ] {
        assert!(!calm(bad).is_empty(), "{bad}");
    }
}

/// The codes of the failure-mode table's rows (`[[mode]] code = "…"`). Its own test checks
/// the rest of each row.
///
/// # Errors
/// Text that isn't TOML, or a `mode` that isn't an array of tables each with a string `code`.
fn failure_mode_codes(text: &str) -> Result<BTreeSet<String>, String> {
    let table: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
    let Some(rows) = table.get("mode") else {
        return Ok(BTreeSet::new());
    };
    let rows = rows.as_array().ok_or("`mode` is not an array of tables")?;
    rows.iter()
        .enumerate()
        .map(|(i, row)| {
            row.get("code")
                .and_then(toml::Value::as_str)
                .map(str::to_string)
                .ok_or(format!("row {i}: no string `code`"))
        })
        .collect()
}

/// A code is made by a test when its string (`"store.busy"`, quotes included) or its constant
/// (`STORE_BUSY`, as a whole identifier) appears in the workspace's test text ([`test_texts`]),
/// or a row of the failure-mode table forces it ([`failure_mode_codes`]).
#[test] // spec: QA-122
fn every_code_is_made_by_a_test() {
    let constants = constants();
    let texts = test_texts();
    let forced =
        failure_mode_codes(&read(FAILURE_MODES)).unwrap_or_else(|e| panic!("{FAILURE_MODES}: {e}"));
    let unmade: Vec<&str> = codes::ALL
        .iter()
        .map(|s: &&CodeSpec| s.code)
        .filter(|code| {
            let constant = constants
                .get(*code)
                .unwrap_or_else(|| panic!("{code}: no constant in {CODES_FILE}"));
            let quoted = format!("\"{code}\"");
            !forced.contains(*code)
                && !texts
                    .iter()
                    .any(|(_, t)| t.contains(&quoted) || has_identifier(t, constant))
        })
        .collect();
    holds_to_its_row(CODES_FILE, &unmade, "that no test makes");

    // The row's reason names exactly the codes it lets through, so a task that makes one
    // removes it from the reason as it lowers the count.
    if let Some(row) = allowed().get(CODES_FILE) {
        let named = codes_named(&row.reason);
        let unmade: BTreeSet<String> = unmade.iter().map(|c| c.to_string()).collect();
        let all: BTreeSet<String> = codes::ALL.iter().map(|s| s.code.to_string()).collect();
        let not_codes: Vec<&String> = named.difference(&all).collect();
        let extra: Vec<&String> = named
            .intersection(&all)
            .filter(|c| !unmade.contains(*c))
            .collect();
        let missing: Vec<&String> = unmade.difference(&named).collect();
        assert!(
            not_codes.is_empty() && extra.is_empty() && missing.is_empty(),
            "{CODES_FILE}: its {CHECK} row's reason in {ALLOW} must name exactly the codes no \
             test makes; names no code: {not_codes:?}; made by a test now (take it out): \
             {extra:?}; not named (write it in): {missing:?}"
        );
    }
}

/// The dotted names in a reason (`store.busy`), each a would-be code.
fn codes_named(reason: &str) -> BTreeSet<String> {
    reason
        .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.'))
        .map(|w| w.trim_matches('.'))
        .filter(|w| w.contains('.'))
        .map(str::to_string)
        .collect()
}

#[test]
fn allow_rows_are_read_strictly() {
    let row = |file: &str, plan: &str| {
        format!(
            "[[allow]]\ncheck = \"{CHECK}\"\nfile = \"{file}\"\ncount = 2\nplan = \"{plan}\"\n\
             reason = \"r: a.b; c.d\"\n"
        )
    };
    let good = allow_rows(&row("x.rs", "plan DF Task 9")).unwrap();
    assert_eq!(good["x.rs"].count, 2);
    let twice = format!("{}{}", row("x.rs", "plan 6b"), row("x.rs", "plan 6b"));
    assert!(
        allow_rows(&twice)
            .unwrap_err()
            .contains("a second row for x.rs")
    );
    assert!(
        allow_rows(&row("x.rs", "DF"))
            .unwrap_err()
            .contains("must name a plan")
    );
    assert!(allow_rows("[[allow]]\ncheck = \"error-catalogue\"\n").is_err());
    assert_eq!(
        codes_named("Task 8 store.busy; Task 13 check.git.repository, x."),
        BTreeSet::from(["store.busy".to_string(), "check.git.repository".to_string()])
    );
}

#[test]
fn failure_mode_rows_name_their_codes() {
    let text = "[[mode]]\ncode = \"a.b\"\nplace = \"process:x\"\nfail_point = \"p=io\"\n\n\
                [[mode]]\ncode = \"c.d\"\nfixture = \"f\"\n";
    assert_eq!(
        failure_mode_codes(text).unwrap(),
        BTreeSet::from(["a.b".to_string(), "c.d".to_string()])
    );
    assert!(failure_mode_codes("").unwrap().is_empty());
    assert!(failure_mode_codes("[[mode]]\nplace = \"x:y\"\n").is_err());
    assert!(failure_mode_codes("mode = 1\n").is_err());
}

#[test]
fn test_modules_are_found() {
    let text = "fn a() {}\n#[cfg(test)]\nmod tests {\n    fn b() {}\n}\nfn c() {}\n\
                #[cfg(test)]\n#[allow(x)]\npub(crate) mod more;\n";
    let (inline, files) = test_modules(Path::new("x.rs"), text);
    assert_eq!(inline, ["#[cfg(test)]\nmod tests {\n    fn b() {}\n}"]);
    assert!(files.is_empty(), "x/more.rs doesn't exist");
    assert!(has_identifier("codes::STORE_BUSY)", "STORE_BUSY"));
    assert!(!has_identifier("STORE_BUSY_X", "STORE_BUSY"));
}
