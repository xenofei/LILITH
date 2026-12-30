//! `Channel::scheme_to_parse` is the one channel name the test guard doesn't check (QA-040): the
//! scheme alone, to parse a link a channel received. Everything that registers, opens or hands
//! on the scheme uses the checked `Env::activation_scheme`. This scan of every crate's sources
//! keeps the unchecked one to where it is defined, the link parser, and the guard's own tests,
//! so a new caller needs a deliberate edit here.

use std::fs;
use std::path::{Path, PathBuf};

const NAME: &str = "scheme_to_parse";

/// The files that may name it in code, relative to `crates/`.
const ALLOWED: &[&str] = &[
    "lil-platform/src/env.rs",
    "lil-platform/tests/guard.rs",
    "lil-qt/src/args.rs",
    "lil-testkit/tests/scheme_to_parse_callers.rs",
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read_dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test] // spec: QA-040
fn scheme_to_parse_is_named_only_where_it_is_allowed() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    rust_files(&crates, &mut files);
    assert!(!files.is_empty(), "no sources found under crates/");

    let mut seen = Vec::new();
    let mut problems = Vec::new();
    for file in &files {
        let rel = file
            .strip_prefix(&crates)
            .expect("under crates/")
            .to_string_lossy()
            .replace('\\', "/");
        let text = fs::read_to_string(file).expect("read source");
        for (i, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("//") || !line.contains(NAME) {
                continue;
            }
            if ALLOWED.contains(&rel.as_str()) {
                seen.push(rel.clone());
            } else {
                problems.push(format!("{rel}:{}: {}", i + 1, line.trim()));
            }
        }
    }
    assert!(
        problems.is_empty(),
        "`{NAME}` is unchecked by the test guard and only for parsing a received link; use \
         `Env::activation_scheme` (or add the file to ALLOWED with a reason):\n{}",
        problems.join("\n")
    );
    for file in ["lil-platform/src/env.rs", "lil-qt/src/args.rs"] {
        assert!(
            seen.iter().any(|s| s == file),
            "{file} no longer names `{NAME}`: the scan's allow list is stale"
        );
    }
}
