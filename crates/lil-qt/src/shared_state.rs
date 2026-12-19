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
/// is copied there. A file that can't be read or written is logged and left: the panel then
/// starts with nothing kept, as with no file, and the next start tries again.
pub fn adopt(app_dir: &Path, shared: &Path) {
    for name in SHARED_FILES {
        let (old, new) = (app_dir.join(name), shared.join(name));
        if new.exists() {
            continue;
        }
        let copied = match retry_shared(|| std::fs::read(&old)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => Err(e),
            Ok(bytes) => write_replacing(&new, &bytes),
        };
        match copied {
            Ok(()) => tracing::info!(
                file = name,
                "a shared panel's state moved to the shared folder"
            ),
            Err(e) => {
                tracing::warn!(file = name, error = %e, "a shared panel's state couldn't be moved")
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
}
