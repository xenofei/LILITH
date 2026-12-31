//! Where a job's files are when its Record step fails: nothing is deleted then, and the error says
//! in which folder they stay.

use std::path::Path;

use lil_protocol::ErrorBody;

use crate::store::{Store, WsPath};

/// Has `error` name the first of `folders` that holds a file, when one does. A line of its own, the
/// folder last (Appendix M "App reports"): an app shows it as a place to open.
pub(super) async fn say_where(store: &Store, folders: Vec<WsPath>, error: &mut ErrorBody) {
    let root = store.root().to_path_buf();
    let looked = tokio::task::spawn_blocking(move || first_in_use(&root, folders));
    if let Ok(Some(folder)) = looked.await {
        error.message = format!(
            "{}\nThe files were made, and are kept in this folder: `{}`",
            error.message,
            folder.as_str()
        );
    }
}

/// The first of `folders`, below `root`, that holds a file.
fn first_in_use(root: &Path, folders: Vec<WsPath>) -> Option<WsPath> {
    folders.into_iter().find(|folder| {
        std::fs::read_dir(lil_platform::fs::long_path(&folder.abs(root)))
            .into_iter()
            .flatten()
            .flatten()
            .any(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
    })
}

#[cfg(test)]
mod tests {
    use lil_testkit::files::write_file;

    use super::*;

    /// One that isn't there or is empty is passed over, also one with only a folder in it.
    #[test] // spec: CORE-128
    fn the_first_folder_with_a_file_is_the_one_named() {
        let dir = tempfile::tempdir().unwrap();
        let folders = || ["gone", "empty", "used", "later"].map(|f| WsPath::parse(f).unwrap());
        write_file(&dir.path().join("empty/sub/a.png"), b"x");
        assert_eq!(first_in_use(dir.path(), folders().to_vec()), None);
        write_file(&dir.path().join("later/a.png"), b"x");
        write_file(&dir.path().join("used/a.png"), b"x");
        let found = first_in_use(dir.path(), folders().to_vec());
        assert_eq!(found, WsPath::parse("used").ok());
    }
}
