//! Undoing a `backup.destination_add` that failed part way (Appendix L): its own new folders on
//! the drive go, and nothing else there. The add makes `<root>\LILITH-Backups\` when it isn't
//! there, runs `restic init` in a temp folder `.adding-<destination id>` inside it, then renames
//! that folder for the repository id restic reports. A step that fails removes the temp folder
//! or the renamed one, and `LILITH-Backups` only when the add made it and it is left empty. An
//! existing `LILITH-Backups` and the repositories in it are never touched.

use std::io;
use std::path::{Path, PathBuf};

use super::drive::BACKUPS_FOLDER;
use crate::store::fsops;

/// The temp folder an add of the destination `id` runs `restic init` in, under `backups`
/// (`<root>\LILITH-Backups`).
pub fn temp_folder(backups: &Path, id: &str) -> PathBuf {
    backups.join(format!(".adding-{id}"))
}

/// Removes what the add of the destination `id` made under `root`: its temp folder, the
/// repository folder `repo_id` when it got that far, and `LILITH-Backups` when the add made it
/// (`!existed`) and it is left empty. Whether every folder it made is gone (a folder that
/// isn't there is gone). It blocks.
pub fn undo(root: &Path, id: &str, repo_id: Option<&str>, existed: bool) -> bool {
    let backups = root.join(BACKUPS_FOLDER);
    let mut made = vec![temp_folder(&backups, id)];
    if let Some(r) = repo_id {
        made.push(backups.join(r));
    }
    let mut gone = true;
    for folder in made {
        match fsops::remove_dir_all(&folder) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => gone = false,
            _ => {}
        }
    }
    if !existed {
        // Not empty: something else is in it now, and it stays.
        let _ = fsops::remove_empty_dir(&backups);
    }
    gone
}
