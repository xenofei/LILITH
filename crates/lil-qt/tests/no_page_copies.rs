//! The apps keep no copy of the explanation pages (QA-111): a panel shows a code's page through
//! `Core.explanationPage`, which reads `lil_protocol::explanations`, the text the core reads too.
//! This reads every `.qml` and `.js` file under `apps/` (the kit's test fixtures aside) and fails
//! on any sentence of any page found in one.

use std::path::Path;

const APPS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../apps");

/// The folders the scan leaves out: the kit's tests (fixtures may quote a page) and build output.
fn skipped(rel: &str, name: &str) -> bool {
    rel == "lil-ui-kit/tests" || matches!(name, "build" | "target" | "node_modules" | ".git")
}

/// Every `.qml` and `.js` file under `dir`, with its path relative to `apps/`.
fn sources(dir: &Path, rel: &str, out: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).expect("the apps folder reads") {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        let here = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        if entry.file_type().unwrap().is_dir() {
            if !skipped(&here, &name) {
                sources(&entry.path(), &here, out);
            }
        } else if name.ends_with(".qml") || name.ends_with(".js") {
            let text = std::fs::read_to_string(entry.path()).expect("a source reads");
            out.push((here, text));
        }
    }
}

/// A page part's sentences, each without its closing stop; the short ones (under 20
/// characters), which ordinary interface words could match, are left out.
fn sentences(part: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut chars = part.chars().peekable();
    while let Some(c) = chars.next() {
        let ends = matches!(c, '.' | '?' | '!') && chars.peek().is_none_or(|n| n.is_whitespace());
        if ends {
            out.push(std::mem::take(&mut current).trim().to_string());
        } else {
            current.push(c);
        }
    }
    out.push(current.trim().to_string());
    out.into_iter()
        .filter(|s| s.chars().count() >= 20)
        .collect()
}

#[test] // spec: QA-111
fn no_app_source_holds_an_explanation_page() {
    let mut files = Vec::new();
    sources(Path::new(APPS), "", &mut files);
    assert!(
        files
            .iter()
            .any(|(rel, _)| rel.ends_with("DiagnosticsPanel.qml")),
        "the scan reads the kit's panels"
    );
    let mut found = Vec::new();
    for (code, page) in lil_protocol::explanations::all() {
        for part in [&page.happened, &page.matters, &page.todo] {
            for sentence in sentences(part) {
                for (rel, text) in &files {
                    if text.contains(&sentence) {
                        found.push(format!("{rel}: {code}: {sentence:?}"));
                    }
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "page text copied into the apps:\n{}",
        found.join("\n")
    );
}

#[test]
fn sentences_split_at_their_stops() {
    assert_eq!(
        sentences("The core stopped answering. Choose Restart the core, which ends its work."),
        [
            "The core stopped answering",
            "Choose Restart the core, which ends its work"
        ]
    );
    assert!(sentences("Too short. Also.").is_empty());
}
