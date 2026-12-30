//! The allow list that only shrinks (PDF-R3, QA-122): `dev/diagnostics-allow.toml`, read by
//! the diagnostics build checks, and the production source those checks scan.
//!
//! Each row is `[[allow]] check, file, count, plan, reason`: `count` is how many sites in
//! `file` (workspace-relative, `/`-separated) `check` lets through. [`mismatches`] holds a
//! check's counts to its rows exactly: a file with more sites than its row allows fails, one
//! with fewer fails too (the row comes down in the same change), and so does a row that
//! matches nothing. The file is protected (`dev/protected-paths.txt`), so a new or raised row
//! needs the owner's approval.
//!
//! A row's `plan` names who fixes its sites: a task of plan DF (`plan DF Task <n>`) or a later
//! plan (`plan <id>`). Only sites that are not what the check looks for (a JSON `"kind"` that
//! isn't an event's) are never fixed: such a row has `plan = "none"`, and its `reason` begins
//! "not an event".

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The allow list, relative to the workspace root.
pub const PATH: &str = "dev/diagnostics-allow.toml";

/// The event registry's check (build check 1, PDF-R4).
pub const EVENT_KIND: &str = "event-kind";

/// Every check that may have rows.
pub const CHECKS: &[&str] = &[
    "background-warning",
    EVENT_KIND,
    "error-catalogue",
    "failure-mode",
];

/// One row of the allow list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowRow {
    pub check: String,
    pub file: String,
    pub count: usize,
    /// The plan (or task of a plan) that fixes the sites.
    pub plan: String,
    pub reason: String,
}

/// The workspace root.
pub fn workspace_root() -> PathBuf {
    crate::bins::workspace_root()
}

/// The rows of an allow list's text.
///
/// # Errors
/// Text that isn't TOML, a top-level key other than `allow`, a row without exactly the five
/// keys, an unknown check, a count below 1, an empty or `\`-separated file, an empty plan or
/// reason, a plan that is neither `plan …` nor `none`, `none` with a reason that doesn't begin
/// "not an event" (module docs), or two rows for one check and file.
pub fn parse(text: &str) -> Result<Vec<AllowRow>, String> {
    let table: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
    if let Some(key) = table.keys().find(|k| *k != "allow") {
        return Err(format!("unknown top-level key {key:?}"));
    }
    let Some(allow) = table.get("allow") else {
        return Ok(Vec::new());
    };
    let rows = allow
        .as_array()
        .ok_or("`allow` is not an array of tables")?;
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for (i, row) in rows.iter().enumerate() {
        let row = row.as_table().ok_or(format!("row {i} is not a table"))?;
        if let Some(key) = row
            .keys()
            .find(|k| !["check", "file", "count", "plan", "reason"].contains(&k.as_str()))
        {
            return Err(format!("row {i}: unknown key {key:?}"));
        }
        let text = |key: &str| {
            row.get(key)
                .and_then(toml::Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .ok_or(format!("row {i}: `{key}` must be a non-empty string"))
        };
        let (check, file, plan, reason) = (
            text("check")?,
            text("file")?,
            text("plan")?,
            text("reason")?,
        );
        if !CHECKS.contains(&check.as_str()) {
            return Err(format!("row {i}: unknown check {check:?}"));
        }
        if file.contains('\\') || file.starts_with('/') {
            return Err(format!(
                "row {i}: {file:?} must be workspace-relative with `/`"
            ));
        }
        let count = row
            .get("count")
            .and_then(toml::Value::as_integer)
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| *n >= 1)
            .ok_or(format!("row {i}: `count` must be a whole number from 1"))?;
        if plan == "none" {
            if !reason.starts_with("not an event") {
                return Err(format!(
                    "row {i}: `plan = \"none\"` is only for sites that are not an event; its \
                     reason must begin \"not an event\""
                ));
            }
        } else if !plan.starts_with("plan ") {
            return Err(format!(
                "row {i}: `plan` {plan:?} must name a plan (`plan DF Task <n>`, `plan <id>`) \
                 or be `none`"
            ));
        }
        if !seen.insert((check.clone(), file.clone())) {
            return Err(format!("row {i}: a second row for {check} {file}"));
        }
        out.push(AllowRow {
            check,
            file,
            count,
            plan,
            reason,
        });
    }
    Ok(out)
}

/// The rows of the workspace's allow list ([`PATH`]). Panics when it can't be read or parsed.
pub fn read() -> Vec<AllowRow> {
    let path = workspace_root().join(PATH);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{} can't be read: {e}", path.display()));
    parse(&text).unwrap_or_else(|e| panic!("{PATH}: {e}"))
}

/// What is wrong between `check`'s rows in `rows` and the sites it `found` per file (files
/// with no site may be left out): one line per file whose count differs from its row's (no
/// row is a count of 0), and per row that matches nothing. Empty when they agree exactly.
pub fn mismatches(rows: &[AllowRow], check: &str, found: &BTreeMap<String, usize>) -> Vec<String> {
    let allowed: BTreeMap<&str, usize> = rows
        .iter()
        .filter(|r| r.check == check)
        .map(|r| (r.file.as_str(), r.count))
        .collect();
    let mut out = Vec::new();
    for (file, &n) in found.iter().filter(|(_, n)| **n > 0) {
        match allowed.get(file.as_str()) {
            None => out.push(format!(
                "{file}: {n} {check} site(s), and {PATH} lets none through"
            )),
            Some(&a) if n > a => out.push(format!(
                "{file}: {n} {check} site(s), more than the {a} its row in {PATH} allows"
            )),
            Some(&a) if n < a => out.push(format!(
                "{file}: {n} {check} site(s), fewer than the {a} its row in {PATH} allows: \
                 lower the row in this change"
            )),
            Some(_) => {}
        }
    }
    for (file, a) in allowed {
        if found.get(file).copied().unwrap_or(0) == 0 {
            out.push(format!(
                "{file}: its {check} row in {PATH} allows {a} site(s) and matches nothing: \
                 remove the row"
            ));
        }
    }
    out
}

/// The production source under `dir` (workspace-relative): each `.rs` file's
/// workspace-relative path (`/`-separated, the allow list's `file`) and its text, with its
/// `#[cfg(test)]` modules cut out. A test module declared out of line
/// (`#[cfg(test)] mod tests;`) leaves out its whole file; an inline one is cut from its
/// attribute to the `}` that closes it at the attribute's indentation (rustfmt's layout).
pub fn production_sources(dir: &str) -> Vec<(String, String)> {
    let root = workspace_root();
    let mut files = Vec::new();
    rust_files(&root.join(dir), &mut files);
    files.sort();
    let mut test_files = BTreeSet::new();
    let mut texts = Vec::new();
    for path in files {
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{} can't be read: {e}", path.display()));
        let (code, out_of_line) = cut_test_modules(&text, &path.display().to_string());
        let base = module_dir(&path);
        for name in out_of_line {
            test_files.insert(base.join(format!("{name}.rs")));
            test_files.insert(base.join(name).join("mod.rs"));
        }
        texts.push((path, code));
    }
    texts
        .into_iter()
        .filter(|(path, _)| !test_files.contains(path))
        .map(|(path, code)| {
            let rel = path.strip_prefix(&root).unwrap_or(&path);
            let rel = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            (rel, code)
        })
        .collect()
}

/// `text` (the file `path`) without its inline `#[cfg(test)]` modules, and the names of the
/// modules it declares out of line under `#[cfg(test)]`. Panics, naming the file and line,
/// when an inline module's closing `}` isn't found at its attribute's indentation.
fn cut_test_modules(text: &str, path: &str) -> (String, Vec<String>) {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut out_of_line = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if line.trim() == "#[cfg(test)]"
            && let Some(next) = lines.get(i + 1)
        {
            let indent = &line[..line.len() - line.trim_start().len()];
            let decl = next.trim();
            let decl = decl
                .strip_prefix("pub(crate) ")
                .or_else(|| decl.strip_prefix("pub "))
                .unwrap_or(decl);
            if let Some(name) = decl.strip_prefix("mod ").and_then(|r| r.strip_suffix(';')) {
                out_of_line.push(name.trim().to_string());
                i += 2;
                continue;
            }
            if decl.starts_with("mod ") && decl.ends_with('{') {
                let close = format!("{indent}}}");
                let end = lines[i + 2..]
                    .iter()
                    .position(|l| *l == close)
                    .map(|k| i + 2 + k + 1)
                    .unwrap_or_else(|| {
                        panic!(
                            "{path}:{}: no `{close}` closes this #[cfg(test)] module at its \
                             indentation; the scan can't tell where it ends",
                            i + 1
                        )
                    });
                // Blank lines keep the line numbers of what follows.
                out.extend(std::iter::repeat_n("", end - i));
                i = end;
                continue;
            }
        }
        out.push(line);
        i += 1;
    }
    (out.join("\n"), out_of_line)
}

/// The folder a file's child modules live in: its own folder for `mod.rs`, `lib.rs` and
/// `main.rs`, else the folder named after it.
fn module_dir(path: &Path) -> PathBuf {
    let parent = path.parent().unwrap_or(Path::new(""));
    match path.file_stem().and_then(|s| s.to_str()) {
        Some("mod" | "lib" | "main") | None => parent.to_path_buf(),
        Some(stem) => parent.join(stem),
    }
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries =
        std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{} can't be read: {e}", dir.display()));
    for entry in entries {
        let path = entry.expect("a folder entry").path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_modules_are_cut() {
        let text = "fn a() {}\n#[cfg(test)]\nmod tests {\n    fn b() {\n    }\n}\nfn c() {}\n\
                    #[cfg(test)]\nmod more;\n";
        let (code, out_of_line) = cut_test_modules(text, "x.rs");
        assert_eq!(
            code.lines().collect::<Vec<_>>(),
            ["fn a() {}", "", "", "", "", "", "fn c() {}"]
        );
        assert_eq!(out_of_line, ["more"]);
    }

    #[test]
    #[should_panic(expected = "x.rs:2: no `}` closes this #[cfg(test)] module")]
    fn an_unclosed_test_module_panics() {
        cut_test_modules(
            "fn a() {}\n#[cfg(test)]\nmod tests {\n    fn b() {}\n  }\n",
            "x.rs",
        );
    }
}
