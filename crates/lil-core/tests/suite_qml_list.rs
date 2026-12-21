//! The suite's QML list: the shareable diagnostics bundle keeps a QML place's file only when it
//! is on the checked-in list `crates/lil-core/src/diagnostics/suite_qml.txt`. Whether the list
//! is the QML files the build ships is checked against CMake's own output, at PR-ready: the
//! CTest `suite_qml_list_matches_cmake` (label `deploy`; locally `ctest --preset deploy` after
//! `cmake --preset dev`). This test checks on every run what needs no build: each listed file
//! exists, the list is sorted with no duplicate, and each line is a `.qml`, `.js` or `.mjs`
//! file. It reads files and writes nothing.

use std::path::Path;

/// The checked-in list, repo-relative.
const LIST: &str = "crates/lil-core/src/diagnostics/suite_qml.txt";

/// What is wrong with the list's text `list`, each line naming the line and what to do;
/// `exists` tells whether a repo-relative file is there.
fn problems(list: &str, exists: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut problems = Vec::new();
    let mut before: Option<&str> = None;
    for (n, line) in list.lines().enumerate() {
        let n = n + 1;
        let line = line.trim_end_matches('\r');
        let extension = line.rsplit_once('.').map(|(_, e)| e);
        if !matches!(extension, Some("qml" | "js" | "mjs")) || line.trim() != line {
            problems.push(format!(
                "{LIST}:{n}: {line:?} is no .qml, .js or .mjs file: remove the line"
            ));
        } else if !exists(line) {
            problems.push(format!(
                "{LIST}:{n}: {line} is not in the repo: remove the line, or run ctest --preset \
                 deploy and copy the new text it writes over the list"
            ));
        }
        match before {
            Some(b) if b == line => {
                problems.push(format!("{LIST}:{n}: {line} is listed twice: remove a line"))
            }
            Some(b) if b > line => problems.push(format!(
                "{LIST}:{n}: {line} comes after {b}: sort the list (byte order)"
            )),
            _ => {}
        }
        before = Some(line);
    }
    if before.is_none() {
        problems.push(format!("{LIST} lists no file"));
    }
    problems
}

/// The checked-in list holds sorted, distinct QML files that exist.
#[test] // spec: QA-084
fn suite_qml_list() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let list = std::fs::read_to_string(root.join(LIST)).expect("the suite's QML list");
    let problems = problems(&list, &|file| root.join(file).is_file());
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Each kind of problem is named with its line and what to do.
#[test] // spec: QA-084
fn a_bad_list_line_is_named() {
    let exists = |file: &str| file != "apps/x/qml/Gone.qml";
    let list = "apps/x/qml/B.qml\napps/x/qml/A.qml\napps/x/qml/A.qml\napps/x/qml/Gone.qml\n\
                apps/x/qml/notes.txt\n";
    let found = problems(list, &exists).join("\n");
    for want in [
        ":2: apps/x/qml/A.qml comes after apps/x/qml/B.qml",
        ":3: apps/x/qml/A.qml is listed twice",
        ":4: apps/x/qml/Gone.qml is not in the repo",
        ":5: \"apps/x/qml/notes.txt\" is no .qml, .js or .mjs file",
    ] {
        assert!(found.contains(want), "{want}:\n{found}");
    }
    let good = "apps/x/qml/A.qml\napps/x/qml/B.js\napps/x/qml/C.mjs\n";
    assert!(problems(good, &exists).is_empty());
    assert!(problems("", &exists).join("\n").contains("lists no file"));
}
