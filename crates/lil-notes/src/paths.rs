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
/// A Windows `\\?\` or `\\?\UNC\` prefix is dropped first (`\\?\UNC\` becomes `\\`). The URL is
/// then cut at its first `?` or `#` and percent-decoded, and `\` is read as `/`.
/// - A `qrc:` URL whose path holds a module's URI as folders (`qrc:/qt/qml/Lilith/UiKit/<rest>`)
///   maps to that module's repo folder and `<rest>`.
/// - A `file:` URL, or a bare local path, inside the checkout maps on the module folder in its
///   path (`…/apps/lil-ui-kit/<rest>`) (P4e-R4a).
/// - The rightmost match wins, and a `<rest>` with a `.` or `..` folder doesn't map.
/// - An unmapped `qrc:` URL is kept as given (cut at `?` or `#`); any other unmapped URL keeps
///   only its file name, so no local path is kept (Appendix K).
///
/// Every URL that doesn't map is marked `unmapped`.
pub fn repo_path(url: &str) -> SourceLoc {
    let unprefixed = match url.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => url.strip_prefix(r"\\?\").unwrap_or(url).to_string(),
    };
    let url = unprefixed.as_str();
    let cut = url.find(['?', '#']).map_or(url, |at| &url[..at]);
    let path = percent_decoded(cut).replace('\\', "/");
    let qrc = is_qrc(&path);
    let local = !qrc && is_local(&path);
    let best = MODULES
        .iter()
        .filter_map(|(uri, folder)| {
            let found = if qrc {
                last_segment(&path, &format!("{}/", uri.replace('.', "/")))
            } else if local {
                last_segment(&path, folder)
            } else {
                None
            }?;
            Some((found, folder))
        })
        .max_by_key(|((start, _), _)| *start);
    let file_name = || path.rsplit('/').next().unwrap_or("").to_string();
    let (file, unmapped) = match best {
        Some(((_, rest), _)) if rest.split('/').any(|seg| seg == "." || seg == "..") => {
            (file_name(), true)
        }
        Some(((_, rest), folder)) => (format!("{folder}{rest}"), false),
        None if qrc => (cut.to_string(), true),
        None => (file_name(), true),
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

/// `s` with every `%XX` decoded; bytes that aren't UTF-8 become U+FFFD.
fn percent_decoded(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        match (
            b[i],
            b.get(i + 1).copied().and_then(hex),
            b.get(i + 2).copied().and_then(hex),
        ) {
            (b'%', Some(hi), Some(lo)) => {
                out.push((hi * 16 + lo) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The start of the last `segment` that begins at a folder boundary of `path`, and what follows
/// it.
fn last_segment<'a>(path: &'a str, segment: &str) -> Option<(usize, &'a str)> {
    path.rmatch_indices(segment)
        .find(|(i, _)| path[..*i].ends_with('/'))
        .map(|(i, _)| (i, &path[i + segment.len()..]))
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

    /// `url` is an unmapped `qrc:` URL kept as `file`.
    fn file_name_kept_whole(url: &str, file: &str) {
        let loc = repo_path(url);
        assert!(loc.unmapped, "{url} was mapped to {}", loc.file);
        assert_eq!(loc.file, file, "{url}");
    }

    /// `url` is unmapped and keeps only `file`: no folder, no user name.
    fn file_name_only(url: &str, file: &str) {
        let loc = repo_path(url);
        assert!(loc.unmapped, "{url} was mapped to {}", loc.file);
        assert_eq!(loc.file, file, "{url}");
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
        // The module URI maps only in a qrc: URL; a file: URL maps only on a module folder.
        file_name_only(
            "file:///X:/work/LILITH/build/dev/bin/Lilith/UiKit/qml/controls/IconButton.qml",
            "IconButton.qml",
        );
        // The rightmost module folder wins, across modules.
        assert_eq!(
            mapped("file:///C:/Users/<user>/apps/lil-ui-kit/LILITH/apps/lil-ui-kit/qml/A.qml"),
            "apps/lil-ui-kit/qml/A.qml"
        );
        assert_eq!(
            mapped("file:///X:/LILITH/apps/lil-ui-kit/X/apps/lil-web/A.qml"),
            "apps/lil-web/A.qml"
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

        // An unmapped qrc: URL is kept as given, cut at `?` or `#`.
        let other = repo_path("qrc:/qt/qml/Other/Thing/Main.qml");
        assert!(other.unmapped);
        assert_eq!(other.file, "qrc:/qt/qml/Other/Thing/Main.qml");
        file_name_kept_whole(
            "qrc:/qt/qml/Other/A.qml?user=<user>",
            "qrc:/qt/qml/Other/A.qml",
        );
        file_name_kept_whole("qrc:/qt/qml/Other/A.qml#<user>", "qrc:/qt/qml/Other/A.qml");

        // A Windows `\\?\` or `\\?\UNC\` path is read without its prefix.
        file_name_only(r"\\?\C:\Users\<user>\y.qml", "y.qml");
        assert_eq!(
            mapped(r"\\?\C:\X\LILITH\apps\lil-web\qml\W.qml"),
            "apps/lil-web/qml/W.qml"
        );
        assert_eq!(
            mapped(r"\\?\UNC\server\share\LILITH\apps\lil-ui-kit\qml\A.qml"),
            "apps/lil-ui-kit/qml/A.qml"
        );
        file_name_only(r"\\?\UNC\server\share\<user>\z.qml", "z.qml");
        // Any other unmapped URL keeps only its file name (Appendix K).
        let neither = repo_path("https://example.invalid/a/b/Remote.qml");
        assert!(neither.unmapped);
        assert_eq!(neither.file, "Remote.qml");
        // A module folder in a URL that isn't local doesn't map.
        file_name_only("https://example.invalid/apps/lil-ui-kit/x.qml", "x.qml");

        // The review's inputs (M1, L4): `.` and `..` after a match, percent-encoded separators,
        // queries and fragments, and a module URI outside a qrc: URL keep only the file name.
        let cases = [
            (
                "file:///C:/Users/<user>/LILITH/apps/lil-ui-kit/../../../<user>/secret.qml",
                "secret.qml",
            ),
            (
                "file:///C:/Users/<user>/LILITH/apps/lil-ui-kit/qml/../../../../Users/<user>/s.qml",
                "s.qml",
            ),
            (
                "qrc:/qt/qml/Lilith/UiKit/../../../../C:/Users/<user>/A.qml",
                "A.qml",
            ),
            ("qrc:/qt/qml/Lilith/UiKit/./A.qml", "A.qml"),
            ("file:///C:/Users/<user>%5Cdocs%5Cy.qml", "y.qml"),
            ("file:///C:%2FUsers%2F<user>%2Fy.qml", "y.qml"),
            (
                "file:///C:/Users/<user>/LILITH/apps/lil-web/%2E%2E/%2E%2E/z.qml",
                "z.qml",
            ),
            (
                "https://example.invalid/a/b/R.qml?user=<user>&token=abc",
                "R.qml",
            ),
            ("https://example.invalid/a/R.qml#<user>", "R.qml"),
            (
                "https://example.invalid/Lilith/UiKit/R.qml?token=abc",
                "R.qml",
            ),
            ("file:///C:/Lilith/UiKit/Users/<user>/A.qml", "A.qml"),
        ];
        for (url, file) in cases {
            file_name_only(url, file);
        }
        // A query or fragment is cut from a mapped URL too.
        assert_eq!(
            mapped("qrc:/qt/qml/Lilith/Web/qml/WebPanel.qml?v=<user>#x"),
            "apps/lil-web/qml/WebPanel.qml"
        );
        // A percent-encoded separator inside the checkout still maps.
        assert_eq!(
            mapped("file:///X:/LILITH/apps%2Flil-ui-kit%2Fqml%2FA.qml"),
            "apps/lil-ui-kit/qml/A.qml"
        );
    }
}
