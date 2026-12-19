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

    // Appendix M names the background failures and the imminent losses.
    let flagged = |f: fn(&codes_meta::CodeMeta) -> bool| -> BTreeSet<String> {
        codes_meta::META
            .iter()
            .filter(|(_, m)| f(m))
            .map(|(s, _)| s.code.to_string())
            .collect()
    };
    assert_eq!(flagged(|m| m.background), appendix_m_true_for("background"));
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

/// A code is made by a test when its string (`"store.busy"`, quotes included) or its constant
/// (`STORE_BUSY`, as a whole identifier) appears in the workspace's test text ([`test_texts`]).
#[test] // spec: QA-122
fn every_code_is_made_by_a_test() {
    let constants = constants();
    let texts = test_texts();
    let unmade: Vec<&str> = codes::ALL
        .iter()
        .map(|s: &&CodeSpec| s.code)
        .filter(|code| {
            let constant = constants
                .get(*code)
                .unwrap_or_else(|| panic!("{code}: no constant in {CODES_FILE}"));
            let quoted = format!("\"{code}\"");
            !texts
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
fn test_modules_are_found() {
    let text = "fn a() {}\n#[cfg(test)]\nmod tests {\n    fn b() {}\n}\nfn c() {}\n\
                #[cfg(test)]\n#[allow(x)]\npub(crate) mod more;\n";
    let (inline, files) = test_modules(Path::new("x.rs"), text);
    assert_eq!(inline, ["#[cfg(test)]\nmod tests {\n    fn b() {}\n}"]);
    assert!(files.is_empty(), "x/more.rs doesn't exist");
    assert!(has_identifier("codes::STORE_BUSY)", "STORE_BUSY"));
    assert!(!has_identifier("STORE_BUSY_X", "STORE_BUSY"));
}
