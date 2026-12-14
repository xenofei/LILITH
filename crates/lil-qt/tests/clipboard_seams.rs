//! The shim's `Clipboard` has two members that aren't for panels (`ClipboardBridge.h`):
//! `cancel()` is `core/CopyOut.qml`'s (and the tests'), the one place that moves the serial
//! between Copy, drag and Copy reference; `runDrags` is the tests' only, as no drag runs in
//! them. This reads every `.qml` and `.js` file under `apps/lil-ui-kit/qml/`.

use std::path::{Path, PathBuf};

const KIT_QML: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../apps/lil-ui-kit/qml");

/// Every `.qml` and `.js` file under `dir`, with its path relative to it (`/` separators).
fn sources(dir: &Path, rel: &str, out: &mut Vec<(String, PathBuf)>) {
    for entry in std::fs::read_dir(dir).expect("the kit's qml folder reads") {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let here = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        if entry.file_type().unwrap().is_dir() {
            sources(&path, &here, out);
        } else if name.ends_with(".qml") || name.ends_with(".js") {
            out.push((here, path));
        }
    }
}

/// Whether `text` writes `runDrags`: an assignment (`runDrags =`, not `==`), a binding
/// (`runDrags:` not after a `.`, as in `PropertyChanges`; `Clipboard.runDrags :` is a read in a
/// `?:`), or the property named as text (`"runDrags"`, as `Binding` or `setProperty` would).
fn writes_run_drags(text: &str) -> bool {
    text.match_indices("runDrags").any(|(at, word)| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].trim_start();
        matches!(before, Some('"' | '\''))
            || (after.starts_with('=') && !after.starts_with("=="))
            || (after.starts_with(':') && before != Some('.'))
    })
}

/// What `text`, the file `rel`, does that it may not.
fn misuses(rel: &str, text: &str) -> Vec<String> {
    let mut found = Vec::new();
    // Known limit: only the literal call is matched, not a spaced (`Clipboard.cancel ()`),
    // bracketed (`Clipboard["cancel"]()`), split or aliased one.
    if text.contains("Clipboard.cancel(") && rel != "core/CopyOut.qml" {
        found.push(format!("{rel} calls Clipboard.cancel()"));
    }
    if writes_run_drags(text) {
        found.push(format!("{rel} writes Clipboard.runDrags"));
    }
    found
}

#[test] // spec: APP-068, APP-069
fn only_copy_out_cancels_and_nothing_writes_run_drags() {
    let mut files = Vec::new();
    sources(Path::new(KIT_QML), "", &mut files);
    assert!(
        files.iter().any(|(rel, _)| rel == "core/CopyOut.qml"),
        "the scan reads the kit's files"
    );
    let found: Vec<String> = files
        .iter()
        .flat_map(|(rel, path)| misuses(rel, &std::fs::read_to_string(path).unwrap()))
        .collect();
    assert!(found.is_empty(), "{found:#?}");
}

#[test] // spec: APP-068, APP-069
fn the_scan_tells_a_misuse_from_other_cancels_and_reads() {
    // CoreCall's and other objects' `cancel()` and a read of `runDrags` are fine.
    assert!(
        misuses(
            "panels/a/A.qml",
            "_call.cancel()\nif (Clipboard.runDrags === true) {}\nconst d = live ? Clipboard.runDrags : false"
        )
        .is_empty()
    );
    assert!(misuses("core/CopyOut.qml", "_take(() => Clipboard.cancel())").is_empty());
    assert_eq!(
        misuses("panels/a/A.qml", "Clipboard.cancel()"),
        ["panels/a/A.qml calls Clipboard.cancel()"]
    );
    for write in [
        "Clipboard.runDrags = false",
        "Clipboard.runDrags=true",
        "PropertyChanges { target: Clipboard; runDrags: false }",
        "Binding { target: Clipboard; property: \"runDrags\"; value: false }",
        "Clipboard.setProperty('runDrags', false)",
    ] {
        assert_eq!(
            misuses("shell/S.qml", write),
            ["shell/S.qml writes Clipboard.runDrags"],
            "{write}"
        );
    }
}
