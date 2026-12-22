//! The long fixes are one list in two places (PDF-R22, PDF-R23): the app's runtime keeps a
//! `diagnostics.fix` whose fix is in `LONG_FIXES` out of the oldest call's 15 s, and the finding
//! page shows the slow line for a fix in its `longFixes`. A fix in one list alone would be either
//! aged at 15 s while the page waits for it, or never told as slow: the two must match.

const FINDING_DETAIL: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../apps/lil-ui-kit/qml/panels/diagnostics/FindingDetail.qml"
);

/// The ids in FindingDetail.qml's `longFixes: [...]`.
fn qml_long_fixes() -> Vec<String> {
    let text = std::fs::read_to_string(FINDING_DETAIL).expect("FindingDetail.qml reads");
    let pat = "readonly property var longFixes: [";
    let at = text
        .find(pat)
        .expect("FindingDetail.qml declares longFixes")
        + pat.len();
    let list = &text[at..at + text[at..].find(']').expect("the list ends")];
    list.split(',')
        .map(|id| id.trim().trim_matches('"').to_string())
        .filter(|id| !id.is_empty())
        .collect()
}

#[test] // spec: PDF-R22, PDF-R23
fn the_finding_pages_long_fixes_are_the_runtimes() {
    let mut qml = qml_long_fixes();
    let mut rust: Vec<String> = lil_qt::answering::LONG_FIXES
        .iter()
        .map(|s| s.to_string())
        .collect();
    qml.sort();
    rust.sort();
    assert!(!rust.is_empty(), "the runtime has long fixes");
    assert_eq!(
        qml, rust,
        "FindingDetail.qml's longFixes against LONG_FIXES"
    );
}
