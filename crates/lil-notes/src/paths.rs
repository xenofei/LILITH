//! QML source URLs to repo-relative paths (QA-093; P4e-R4, P4e-R4a), so no local path reaches
//! the model or the repo.

use crate::SourceLoc;

/// QML module URIs and the repo folders they live in (Appendix K, "Source paths").
const MODULES: [(&str, &str); 3] = [
    ("Lilith.UiKit", "apps/lil-ui-kit/"),
    ("Lilith.Web", "apps/lil-web/"),
    ("Lilith.Shim", "apps/lil-qt-shim/"),
];

/// Where `url` is in the repo. `line` and `column` are `None` and `qml_type` empty: the caller
/// fills them from what the QML engine recorded.
///
/// - A URL whose path holds a module's URI as folders (`…/Lilith/UiKit/<rest>`, as Qt's
///   resource prefix and build folders give it) maps to that module's repo folder and `<rest>`.
/// - A `file:` URL, or a bare local path, inside the checkout maps on the module folder found in
///   it (`…/apps/lil-ui-kit/<rest>`); any other keeps only its file name (P4e-R4a).
/// - An unmapped `qrc:` URL is kept as given; any other unmapped URL (`https:` and the like)
///   keeps only its file name (Appendix K).
///
/// Every URL that doesn't map is marked `unmapped`.
pub fn repo_path(url: &str) -> SourceLoc {
    let path = url.replace('\\', "/");
    let local = is_local(&path);
    let mapped = MODULES.iter().find_map(|(uri, folder)| {
        let as_folders = format!("{}/", uri.replace('.', "/"));
        after_segment(&path, &as_folders)
            .or_else(|| local.then(|| after_segment(&path, folder)).flatten())
            .map(|rest| format!("{folder}{rest}"))
    });
    let (file, unmapped) = match mapped {
        Some(file) => (file, false),
        None if is_qrc(&path) => (url.to_string(), true),
        None => (path.rsplit('/').next().unwrap_or("").to_string(), true),
    };
    SourceLoc {
        file,
        line: None,
        column: None,
        qml_type: String::new(),
        unmapped,
    }
}

/// A `file:` URL, or a path with a drive letter or a leading `/`: a place on this PC.
fn is_local(path: &str) -> bool {
    let b = path.as_bytes();
    path.get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("file:"))
        || (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':')
        || path.starts_with('/')
}

/// A `qrc:` URL.
fn is_qrc(path: &str) -> bool {
    path.get(..4)
        .is_some_and(|s| s.eq_ignore_ascii_case("qrc:"))
}

/// What follows the first `segment` that starts at a folder boundary of `path`.
fn after_segment<'a>(path: &'a str, segment: &str) -> Option<&'a str> {
    path.match_indices(segment)
        .find(|(i, _)| path[..*i].ends_with('/'))
        .map(|(i, _)| &path[i + segment.len()..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mapped(url: &str) -> String {
        let loc = repo_path(url);
        assert!(!loc.unmapped, "{url} was left unmapped");
        assert_eq!((loc.line, loc.column), (None, None));
        loc.file
    }

    #[test] // spec: QA-093
    fn repo_path_maps_the_three_modules_and_marks_others_unmapped() {
        // The qrc: form, as Qt's resource prefix /qt/qml/ gives it, for each module.
        assert_eq!(
            mapped("qrc:/qt/qml/Lilith/UiKit/qml/shell/TopBar.qml"),
            "apps/lil-ui-kit/qml/shell/TopBar.qml"
        );
        assert_eq!(
            mapped("qrc:/qt/qml/Lilith/Web/qml/WebPanel.qml"),
            "apps/lil-web/qml/WebPanel.qml"
        );
        assert_eq!(
            mapped("qrc:///qt/qml/Lilith/Shim/Probe.qml"),
            "apps/lil-qt-shim/Probe.qml"
        );
        // The file: form: inside the checkout, matched on a module folder (P4e-R4a).
        assert_eq!(
            mapped("file:///C:/Users/<user>/src/LILITH/apps/lil-ui-kit/qml/shell/TopBar.qml"),
            "apps/lil-ui-kit/qml/shell/TopBar.qml"
        );
        assert_eq!(
            mapped(r"file:///X:\work\LILITH\apps\lil-web\qml\WebPanel.qml"),
            "apps/lil-web/qml/WebPanel.qml"
        );
        assert_eq!(
            mapped("file:///X:/work/LILITH/apps/lil-qt-shim/qml/Probe.qml"),
            "apps/lil-qt-shim/qml/Probe.qml"
        );
        // A file: URL from a module's build output folder maps by its module URI.
        assert_eq!(
            mapped("file:///X:/work/LILITH/build/dev/qml/Lilith/UiKit/qml/controls/IconButton.qml"),
            "apps/lil-ui-kit/qml/controls/IconButton.qml"
        );
        // A name that only ends like a module or its folder is not that module.
        assert!(repo_path("qrc:/qt/qml/NotLilith/UiKit/A.qml").unmapped);
        assert!(repo_path("file:///X:/myapps/lil-web/A.qml").unmapped);

        // Any other file: URL keeps no local path: only its file name (P4e-R4a).
        let local = repo_path("file:///C:/Users/<user>/x/y.qml");
        assert!(local.unmapped);
        assert_eq!(local.file, "y.qml");
        assert!(!local.file.contains("Users") && !local.file.contains("<user>"));
        // A bare local path is a local path too.
        let bare = repo_path(r"C:\Users\<user>\x\Loose.qml");
        assert!(bare.unmapped);
        assert_eq!(bare.file, "Loose.qml");

        // An unmapped qrc: URL is kept as given.
        let other = repo_path("qrc:/qt/qml/Other/Thing/Main.qml");
        assert!(other.unmapped);
        assert_eq!(other.file, "qrc:/qt/qml/Other/Thing/Main.qml");
        // Any other unmapped URL keeps only its file name (Appendix K).
        let neither = repo_path("https://example.invalid/a/b/Remote.qml");
        assert!(neither.unmapped);
        assert_eq!(neither.file, "Remote.qml");
    }
}
