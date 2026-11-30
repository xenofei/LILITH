//! The ComfyUI inbox's view of an engine's output folder (CORE-179, P4b-R14): a folder outside
//! every workspace, listed and watched without ever following a reparse point.
//!
//! - [`scan_output`] lists every file under the folder, recursively, with its size, last write
//!   and file id from an attribute-only open (`FILE_FLAG_OPEN_REPARSE_POINT`: a link is never
//!   followed, a cloud placeholder never hydrated). A reparse point, file or folder, is listed
//!   as one [`OutputFile`] with `link` set and is never entered.
//! - [`being_written`] tells a file another handle still writes from one that is done.
//! - [`OutputWatch`] is a `ReadDirectoryChangesW` watch of the folder ([`DirWatcher`]): its
//!   changes only say that the folder should be scanned again. It refuses a folder that is
//!   itself a reparse point, so the watch never reaches through a link either. The caller
//!   rescans on a timer as well (the inbox's 10 s fallback), since a watch can lose changes.

use std::io;
use std::path::{Path, PathBuf};

use tokio::sync::mpsc::UnboundedReceiver;

use crate::fs::{FileIdentity, identity, long_path};
use crate::watcher::{DirChange, DirWatcher, MAX_BUFFER_BYTES};

/// `FILE_ATTRIBUTE_DIRECTORY`.
const DIRECTORY: u32 = 0x10;
/// `FILE_ATTRIBUTE_REPARSE_POINT`.
pub const REPARSE_POINT: u32 = 0x400;
/// The deepest folder [`scan_output`] enters below the root.
pub const MAX_DEPTH: usize = 32;

/// One entry [`scan_output`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputFile {
    /// Relative to the scanned folder, `/`-separated, as found on disk.
    pub rel: String,
    pub path: PathBuf,
    /// A reparse point (a symbolic link, a junction, a mount point or any other): never
    /// followed or read.
    pub link: bool,
    /// Its identity from an attribute-only open of the entry itself.
    pub identity: FileIdentity,
}

/// Every file under `folder` (module docs), sorted by `rel`. A subfolder that can't be listed
/// is skipped; entries that vanish while the scan runs are left out.
///
/// # Errors
/// `folder` itself can't be listed (it doesn't exist, say).
pub fn scan_output(folder: &Path) -> io::Result<Vec<OutputFile>> {
    let mut found = Vec::new();
    let mut todo: Vec<(PathBuf, String, usize)> = vec![(folder.to_path_buf(), String::new(), 0)];
    while let Some((dir, prefix, depth)) = todo.pop() {
        let entries = match std::fs::read_dir(long_path(&dir)) {
            Ok(entries) => entries,
            Err(e) if depth == 0 => return Err(e),
            Err(_) => continue,
        };
        let mut files = Vec::new();
        let mut dirs = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = dir.join(&name);
            let rel = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            let Ok(id) = identity(&path) else {
                continue;
            };
            let link = id.attributes & REPARSE_POINT != 0;
            if !link && id.attributes & DIRECTORY != 0 {
                if depth < MAX_DEPTH {
                    dirs.push((path, rel, depth + 1));
                }
                continue;
            }
            files.push(OutputFile {
                rel,
                path,
                link,
                identity: id,
            });
        }
        // A subfolder made a link after its entry was read (a junction is a folder first,
        // then a reparse point) may have been listed through the link: what was listed is
        // dropped, and the folder is the link it now is.
        if depth > 0 {
            match identity(&dir) {
                Ok(id) if id.attributes & REPARSE_POINT == 0 => {}
                Ok(id) => {
                    found.push(OutputFile {
                        rel: prefix,
                        path: dir,
                        link: true,
                        identity: id,
                    });
                    continue;
                }
                Err(_) => continue,
            }
        }
        found.extend(files);
        todo.extend(dirs);
    }
    found.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(found)
}

/// The identity of the file `path` itself (an attribute-only open that never follows a link):
/// what the inbox compares across its stability wait.
///
/// # Errors
/// The file can't be opened for its attributes.
pub fn output_identity(path: &Path) -> io::Result<FileIdentity> {
    identity(path)
}

/// Whether another handle may still be writing `path`: a read-only open that lets others only
/// read fails with a sharing violation while any handle holds write access (ComfyUI keeps its
/// file open until the save ends). The handle is closed at once. A file that can't be opened
/// for another reason (gone, access denied) is not called written.
pub fn being_written(path: &Path) -> bool {
    /// `ERROR_SHARING_VIOLATION`.
    const SHARING_VIOLATION: i32 = 32;
    match crate::fs::open_shared(path, crate::fs::Share::Read) {
        Ok(file) => {
            drop(file);
            false
        }
        Err(e) => e.raw_os_error() == Some(SHARING_VIOLATION),
    }
}

/// A `ReadDirectoryChangesW` watch of an output folder (module docs). Dropping it stops it.
#[derive(Debug)]
pub struct OutputWatch {
    _watcher: DirWatcher,
}

impl OutputWatch {
    /// Starts watching `folder` and its subtree; each change arrives on the receiver.
    ///
    /// # Errors
    /// `folder` is a reparse point (`InvalidInput`), or the watch can't start
    /// ([`DirWatcher::start`]'s errors).
    pub fn start(folder: &Path) -> io::Result<(OutputWatch, UnboundedReceiver<DirChange>)> {
        let id = identity(folder)?;
        if id.attributes & REPARSE_POINT != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the output folder is a link; it is never watched through one",
            ));
        }
        let (watcher, rx) = DirWatcher::start(folder, MAX_BUFFER_BYTES)?;
        Ok((OutputWatch { _watcher: watcher }, rx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: CORE-179
    fn the_scan_lists_files_recursively_and_never_enters_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("output");
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir_all(out.join("sub")).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(out.join("a.png"), b"aa").unwrap();
        std::fs::write(out.join("sub").join("b.png"), b"bbb").unwrap();
        std::fs::write(elsewhere.join("secret.png"), b"s").unwrap();
        crate::fs::create_junction(&out.join("linked"), &elsewhere).unwrap();
        let found = scan_output(&out).unwrap();
        let rels: Vec<(&str, bool)> = found.iter().map(|f| (f.rel.as_str(), f.link)).collect();
        assert_eq!(
            rels,
            [("a.png", false), ("linked", true), ("sub/b.png", false)]
        );
        assert_eq!(found[2].identity.size, 3);
        assert!(scan_output(&dir.path().join("missing")).is_err());
        // A linked output folder is never watched.
        assert!(OutputWatch::start(&out.join("linked")).is_err());
        let (watch, _rx) = OutputWatch::start(&out).unwrap();
        drop(watch);
    }

    #[test] // spec: CORE-179
    fn a_file_held_open_for_writing_is_being_written() {
        use std::io::Write as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(b"part").unwrap();
        assert!(being_written(&path));
        drop(file);
        assert!(!being_written(&path));
        assert!(!being_written(&dir.path().join("missing.png")));
    }
}
