//! The shared panels' state folder (Appendix J "App state", "Shared panels keep one state"):
//! `<local dir>\shell\`. The state of a shared panel, the Asset browser's `browser.json` and the
//! Jobs panel's `jobs.json` (and any later shared panel's file), lives there and is read by every
//! app that shows the panel; only `layout.json` and `state.json` stay per app under
//! `apps\<app>\` ([`lil_platform::Env::app_state_dir`]).
//!
//! An earlier build kept these files in the app's own folder. [`adopt`] takes each over once, at
//! the app's start, when the shared folder doesn't have it yet: the old file is read and written to
//! the shared folder (through `replace_file`), and left where it was, unread from then on.

use std::io;
use std::path::{Path, PathBuf};

use lil_platform::Env;
use lil_protocol::codes::APP_STATE_UNUSABLE;

use crate::browser_state::BROWSER_FILE;
use crate::jobs_state::JOBS_FILE;
use crate::layout_file::{retry_shared, write_replacing};

/// The shared folder's name under the local data folder.
pub const SHARED_DIR: &str = "shell";

/// The shared panels' files.
pub const SHARED_FILES: [&str; 2] = [BROWSER_FILE, JOBS_FILE];

/// `env`'s shared panel state folder, `<local dir>\shell`.
pub fn shared_state_dir(env: &Env) -> PathBuf {
    env.local_dir().join(SHARED_DIR)
}

/// Takes over the shared files an earlier build kept in `app_dir`: each one `shared` doesn't have
/// is copied there. A file that can't be read or written is logged, reported
/// (`app.state_unusable`, Appendix M "App reports") and left: the panel then starts with nothing
/// kept, as with no file, and the next start tries again. The adoption of a file runs once for
/// good, so a copy made settles it (a settled pass) rather than passing. A start that finds the
/// shared file there already, or the old one gone, has nothing to do and sends nothing: it
/// didn't run the move, so it says nothing of a failed one (Appendix M "Codes' diagnostics
/// metadata").
pub fn adopt(app_dir: &Path, shared: &Path) {
    for name in SHARED_FILES {
        let (old, new) = (app_dir.join(name), shared.join(name));
        let at = crate::diagnostics::At::file("shared_state.adopt", &new);
        if new.exists() {
            continue;
        }
        let copied = match retry_shared(|| std::fs::read(&old)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => Err(e),
            Ok(bytes) => write_replacing(&new, &bytes),
        };
        match copied {
            Ok(()) => {
                tracing::info!(
                    file = name,
                    "a shared panel's state moved to the shared folder"
                );
                crate::diagnostics::settled(&APP_STATE_UNUSABLE, &at);
            }
            Err(e) => {
                tracing::warn!(file = name, error = %e, "a shared panel's state couldn't be moved");
                crate::diagnostics::report(
                    &APP_STATE_UNUSABLE,
                    &at,
                    "A shared panel's state couldn't be moved to the shared folder.",
                    crate::diagnostics::io_data(&e),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lil_testkit::files::write_file;

    #[test] // spec: APP-157, APP-114
    fn an_app_s_old_files_are_adopted_once_and_never_over_the_shared_ones() {
        let tmp = tempfile::tempdir().unwrap();
        let (app, shared) = (
            tmp.path().join("apps").join("image"),
            tmp.path().join("shell"),
        );
        write_file(&app.join(BROWSER_FILE), br#"{"version": 1, "sources": {}}"#);
        write_file(&app.join("layout.json"), b"{}");
        adopt(&app, &shared);
        assert_eq!(
            std::fs::read(shared.join(BROWSER_FILE)).unwrap(),
            br#"{"version": 1, "sources": {}}"#
        );
        assert!(app.join(BROWSER_FILE).exists(), "the old file is left");
        assert!(!shared.join(JOBS_FILE).exists(), "nothing to adopt");
        assert!(
            !shared.join("layout.json").exists(),
            "the layout stays per app"
        );

        // Once the shared folder has a file, the app's is never read again.
        write_file(
            &shared.join(BROWSER_FILE),
            br#"{"version": 1, "last_source": "all"}"#,
        );
        write_file(
            &app.join(JOBS_FILE),
            br#"{"version": 1, "cleared_before": {}}"#,
        );
        adopt(&app, &shared);
        assert_eq!(
            std::fs::read(shared.join(BROWSER_FILE)).unwrap(),
            br#"{"version": 1, "last_source": "all"}"#
        );
        assert_eq!(
            std::fs::read(shared.join(JOBS_FILE)).unwrap(),
            br#"{"version": 1, "cleared_before": {}}"#
        );
    }

    /// Appendix M "App reports": only a copy made settles the adoption. One that fails is
    /// reported; a later start that finds the shared file there already (written by another
    /// app, say) or the old one gone didn't run the move, so it sends nothing.
    #[test] // spec: APP-157, QA-114
    fn only_a_copy_made_settles_the_adoption() {
        let tmp = tempfile::tempdir().unwrap();
        let (app, shared) = (
            tmp.path().join("apps").join("image"),
            tmp.path().join("shell"),
        );
        write_file(&app.join(BROWSER_FILE), br#"{"version": 1, "sources": {}}"#);
        // The shared folder's name is taken by a file, so nothing can be written there.
        write_file(&shared, b"not a folder");
        let ((), seen) = crate::diagnostics::test_route::capture(|| adopt(&app, &shared));
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert_eq!(seen[0]["code"], "app.state_unusable", "{seen:?}");
        assert_eq!(seen[0]["place"], "file:browser.json", "{seen:?}");

        // The next start finds the shared file written meanwhile: no pass, settled or not.
        std::fs::remove_file(&shared).unwrap();
        write_file(&shared.join(BROWSER_FILE), br#"{"version": 1}"#);
        let ((), seen) = crate::diagnostics::test_route::capture(|| adopt(&app, &shared));
        assert!(seen.is_empty(), "{seen:?}");

        // A copy made settles.
        write_file(
            &app.join(JOBS_FILE),
            br#"{"version": 1, "cleared_before": {}}"#,
        );
        let ((), seen) = crate::diagnostics::test_route::capture(|| adopt(&app, &shared));
        assert_eq!(
            seen,
            [
                serde_json::json!({"pass": "app.state_unusable", "place": "file:jobs.json",
                                "op": "shared_state.adopt", "settled": true})
            ]
        );
    }
}
