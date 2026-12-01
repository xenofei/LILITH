//! The ComfyUI inbox's view of an engine's output folder (CORE-179, P4b-R14): a folder outside
//! every workspace, listed and watched without ever following a reparse point.
//!
//! - [`scan_output`] lists every file under the folder, recursively, from the folder listings
//!   themselves: each entry's size, last write and attributes come from its directory entry,
//!   and a file is opened for its file id (an attribute-only open, `FILE_FLAG_OPEN_REPARSE_POINT`:
//!   never followed, a cloud placeholder never hydrated) only when the caller asks. A reparse
//!   point, file or folder, is listed as one [`OutputFile`] with `link` set and is never
//!   entered; a subfolder that became one while it was listed is listed as that link, and what
//!   was listed in it is dropped. A name that isn't valid Unicode is listed with `lossy` set.
//! - [`open_source`] opens a listed file for reading as the inbox copies it, never through a
//!   reparse point at its last component, with one of five outcomes ([`Source`]): opened
//!   (a plain file inside the output folder, every link on the way followed, and still the
//!   file the scan saw, its file id), outside (its final path isn't under the output folder's
//!   canonical path as the watch kept it at its start: a folder on the way, or the output
//!   folder itself, swapped for a link), refused (a reparse point or a folder at the path),
//!   cloud-only (a placeholder whose data isn't on this machine: never read, since reading
//!   would download it) or gone (missing, or another file than the one listed). Each check is
//!   made first through an attribute-only open, which reads no data, and again on the handle
//!   opened for reading.
//! - [`being_written`] tells a file another handle still writes from one that is done. Like
//!   the read open of [`open_source`], it is a data-access open: both come after an
//!   attribute-only look that found no placeholder bits, so only a file that becomes
//!   cloud-only between that look and the open reaches one (whether it is downloaded then is
//!   up to the cloud provider).
//! - [`resolve_output`] gives the folder to list and watch ([`OutputRoot`]): an output folder
//!   that is itself a link (moved to another drive with a junction, say) is resolved once to
//!   its final target; links below it are still listed as links and never followed. The folder
//!   kept is its canonical path (every link on the way resolved, so no link above it is walked
//!   and a file's path is its true location), with its identity: [`OutputRoot::unchanged`]
//!   tells whether the folder at that path is still that directory and the configured folder
//!   still resolves to it.
//! - [`OutputWatch`] is a `ReadDirectoryChangesW` watch of the folder ([`DirWatcher`]): its
//!   changes only say that the folder should be scanned again. It refuses a folder that is
//!   itself a reparse point, so the caller watches the resolved folder. The caller rescans on a
//!   timer as well (the inbox's 10 s fallback), since a watch can lose changes.

use std::fs::File;
use std::io;
use std::os::windows::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use tokio::sync::mpsc::UnboundedReceiver;

use crate::fs::{
    FileIdentity, file_under, identity, identity_and_place, identity_of, long_path,
    open_read_no_follow,
};
use crate::paths::{folder_key, relative_under, strip_verbatim};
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
    /// Relative to the scanned folder, `/`-separated; shown lossily when `lossy`.
    pub rel: String,
    /// The entry's real path (its name as on disk, Unicode or not).
    pub path: PathBuf,
    /// A reparse point (a symbolic link, a junction, a mount point or any other): never
    /// followed or read.
    pub link: bool,
    /// Its name, or a folder's name on the way, isn't valid Unicode.
    pub lossy: bool,
    /// `identity` comes from an open of the entry itself, with its volume and file id; without
    /// it, only the size, the last write and the attributes are known (from the listing).
    pub opened: bool,
    pub identity: FileIdentity,
}

/// Every file under `folder` (module docs), sorted by `rel`. A file `open` says yes to (given
/// as listed) is opened for its identity; one that vanished meanwhile is left out. A subfolder
/// that can't be listed is skipped.
///
/// # Errors
/// `folder` itself can't be listed (it doesn't exist, say).
pub fn scan_output(
    folder: &Path,
    open: impl Fn(&OutputFile) -> bool,
) -> io::Result<Vec<OutputFile>> {
    let mut found = Vec::new();
    let mut todo: Vec<(PathBuf, String, bool, usize)> =
        vec![(folder.to_path_buf(), String::new(), false, 0)];
    while let Some((dir, prefix, lossy_dir, depth)) = todo.pop() {
        let entries = match std::fs::read_dir(long_path(&dir)) {
            Ok(entries) => entries,
            Err(e) if depth == 0 => return Err(e),
            Err(_) => continue,
        };
        let mut files = Vec::new();
        let mut dirs = Vec::new();
        for entry in entries.flatten() {
            let os_name = entry.file_name();
            let (name, lossy) = match os_name.to_str() {
                Some(name) => (name.to_string(), lossy_dir),
                None => (os_name.to_string_lossy().into_owned(), true),
            };
            let path = dir.join(&os_name);
            let rel = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            // The directory entry's own data: no open.
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let attributes = meta.file_attributes();
            let link = attributes & REPARSE_POINT != 0;
            if !link && attributes & DIRECTORY != 0 {
                if depth < MAX_DEPTH {
                    dirs.push((path, rel, lossy, depth + 1));
                }
                continue;
            }
            let mut file = OutputFile {
                rel,
                path,
                link,
                lossy,
                opened: false,
                identity: FileIdentity {
                    volume_serial: 0,
                    file_id: None,
                    size: meta.file_size(),
                    last_write: i64::try_from(meta.last_write_time()).unwrap_or(i64::MAX),
                    change_time: None,
                    attributes,
                },
            };
            if !link && open(&file) {
                let Ok(id) = identity(&file.path) else {
                    continue;
                };
                file.link = id.attributes & REPARSE_POINT != 0;
                file.identity = id;
                file.opened = true;
            }
            files.push(file);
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
                        lossy: lossy_dir,
                        opened: true,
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

/// The identity of the file `path` itself (an attribute-only open that never follows a link
/// at its last component): what the inbox compares across its stability wait.
///
/// # Errors
/// The file can't be opened for its attributes.
pub fn output_identity(path: &Path) -> io::Result<FileIdentity> {
    identity(path)
}

/// Whether two identities name the same file: the same volume and file id, or, where there is
/// no file id (FAT), the same size and last write.
pub fn same_file(a: &FileIdentity, b: &FileIdentity) -> bool {
    a.volume_serial == b.volume_serial
        && a.file_id == b.file_id
        && (a.file_id.is_some() || (a.size == b.size && a.last_write == b.last_write))
}

/// What [`open_source`] found at a listed file's path.
#[derive(Debug)]
pub enum Source {
    /// The file the scan saw, a plain file inside the folder: read through this handle only.
    Opened(File),
    /// A path that leads outside the folder once every link on the way is followed (a folder
    /// on the way, or the folder itself, swapped for a junction): nothing was read.
    Outside,
    /// A reparse point (or a folder) at the path.
    Refused,
    /// A cloud-only placeholder ([`FileIdentity::is_cloud_placeholder`]): nothing was read.
    CloudOnly,
    /// No file at the path, or a plain file inside the folder that isn't the one listed (a
    /// save that replaced it), or a file the scan didn't open for its id: the caller scans
    /// again.
    Gone,
}

/// What a look at a listed file says before it is read (`inside`: its final path is under the
/// kept root): `None` when it may be read.
fn looked(inside: bool, now: &FileIdentity) -> Option<Source> {
    if !inside {
        Some(Source::Outside)
    } else if now.attributes & (REPARSE_POINT | DIRECTORY) != 0 {
        Some(Source::Refused)
    } else if now.is_cloud_placeholder() {
        Some(Source::CloudOnly)
    } else {
        None
    }
}

/// Opens the listed `file` for reading (module docs). `root` is the output folder's canonical
/// path as the watch kept it ([`OutputRoot::folder`]); it is never canonicalised again. An
/// attribute-only open looks first: outside when its final path isn't under `root`, refused
/// when it isn't a plain file, cloud-only when its attributes mark a placeholder. Only then is
/// the file opened for reading, and the handle is checked the same way (no byte is read
/// through it before), then called gone when it isn't the file the scan saw ([`same_file`]
/// with its opened identity).
///
/// # Errors
/// The file can't be opened for another reason than its absence, or its identity read.
pub fn open_source(root: &Path, file: &OutputFile) -> io::Result<Source> {
    let (attrs, place) = match identity_and_place(&file.path) {
        Ok(found) => found,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Source::Gone),
        Err(e) => return Err(e),
    };
    if let Some(source) = looked(relative_under(root, &place).is_some(), &attrs) {
        return Ok(source);
    }
    let handle = match open_read_no_follow(&file.path) {
        Ok(handle) => handle,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Source::Gone),
        Err(e) => return Err(e),
    };
    let now = identity_of(&handle)?;
    if let Some(source) = looked(file_under(&handle, root).is_some(), &now) {
        return Ok(source);
    }
    if !file.opened || !same_file(&now, &file.identity) {
        return Ok(Source::Gone);
    }
    Ok(Source::Opened(handle))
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

/// The output folder as a watch resolved it at its start ([`resolve_output`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputRoot {
    /// What is listed, watched and named: where the configured folder (or its final target,
    /// when it is itself a link) really is, every link on the way resolved
    /// ([`crate::fs::final_path`] of the same open that read `identity`); the configured
    /// spelling while it doesn't exist. What [`open_source`] compares a file's final path
    /// with, never canonicalised again.
    pub folder: PathBuf,
    /// [`folder_key`] of `folder`: how folders are compared.
    pub key: String,
    /// The folder's identity (its volume and file id); `None` when it didn't exist.
    pub identity: Option<FileIdentity>,
}

impl OutputRoot {
    /// Whether this is still the folder to read (module docs): the folder at `folder` is still
    /// the directory resolved (its volume and file id, and not a reparse point; still missing
    /// when it was), and the configured folder `configured` still resolves to `folder`
    /// ([`folder_key`]). Any other answer, an error included, is a change.
    pub fn unchanged(&self, configured: &Path) -> bool {
        let here = match identity(&self.folder) {
            Ok(id) => Some(id),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(_) => return false,
        };
        let same = match (here, self.identity) {
            (None, None) => true,
            (Some(now), Some(then)) => {
                now.attributes & REPARSE_POINT == 0
                    && now.volume_serial == then.volume_serial
                    && now.file_id == then.file_id
            }
            _ => false,
        };
        same && resolve_output(configured).is_ok_and(|now| now.key == self.key)
    }
}

/// The folder to list and watch for the configured output folder `configured` (module docs):
/// its final target when `configured` is itself a reparse point, once, with every link on the
/// way followed; `configured` itself otherwise. The folder kept is its canonical path, read
/// with its identity through one attribute-only open; a folder that doesn't exist (yet) has
/// neither, and keeps the configured spelling.
///
/// # Errors
/// The folder is a link whose target can't be reached (it is never read through one), or it
/// can't be looked at for another reason than its absence.
pub fn resolve_output(configured: &Path) -> io::Result<OutputRoot> {
    let folder = match identity(configured) {
        Ok(id) if id.attributes & REPARSE_POINT != 0 => {
            strip_verbatim(&std::fs::canonicalize(long_path(configured))?)
        }
        _ => configured.to_path_buf(),
    };
    let (identity, place) = match identity_and_place(&folder) {
        Ok((id, _)) if id.attributes & REPARSE_POINT != 0 => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the output folder is a link; it is never read through one",
            ));
        }
        Ok((id, place)) => (Some(id), place),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (None, folder.clone()),
        Err(e) => return Err(e),
    };
    Ok(OutputRoot {
        key: folder_key(&folder),
        folder: place,
        identity,
    })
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
        let found = scan_output(&out, |_| true).unwrap();
        let rels: Vec<(&str, bool)> = found.iter().map(|f| (f.rel.as_str(), f.link)).collect();
        assert_eq!(
            rels,
            [("a.png", false), ("linked", true), ("sub/b.png", false)]
        );
        assert_eq!(found[2].identity.size, 3);
        assert!(found[2].opened && found[2].identity.file_id.is_some());
        assert!(scan_output(&dir.path().join("missing"), |_| true).is_err());
        // A linked output folder is never watched.
        assert!(OutputWatch::start(&out.join("linked")).is_err());
        let (watch, _rx) = OutputWatch::start(&out).unwrap();
        drop(watch);
    }

    #[test] // spec: CORE-179
    fn the_scan_opens_only_the_files_asked_for() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("output");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("seen.png"), b"aaaa").unwrap();
        std::fs::write(out.join("new.png"), b"bb").unwrap();
        let asked = std::cell::RefCell::new(Vec::new());
        let found = scan_output(&out, |f| {
            asked.borrow_mut().push((f.rel.clone(), f.identity.size));
            f.rel == "new.png"
        })
        .unwrap();
        // Each file is offered with its listed size; only the one asked for is opened.
        assert_eq!(
            asked.into_inner(),
            [("new.png".to_string(), 2), ("seen.png".to_string(), 4)]
        );
        let opened: Vec<(&str, bool)> = found.iter().map(|f| (f.rel.as_str(), f.opened)).collect();
        assert_eq!(opened, [("new.png", true), ("seen.png", false)]);
        assert!(found[1].identity.file_id.is_none());
        let listed = crate::fs::identity(&out.join("seen.png")).unwrap();
        assert_eq!(found[1].identity.size, listed.size);
        assert_eq!(found[1].identity.last_write, listed.last_write);
    }

    #[test] // spec: CORE-179
    fn a_name_that_isnt_unicode_is_listed_lossily() {
        use std::os::windows::ffi::OsStringExt as _;
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("output");
        std::fs::create_dir_all(&out).unwrap();
        let name = std::ffi::OsString::from_wide(&[0xD800, u16::from(b'a'), u16::from(b'.')])
            .into_string()
            .unwrap_err();
        let mut name = name;
        name.push("png");
        std::fs::write(out.join(&name), b"x").unwrap();
        let found = scan_output(&out, |_| true).unwrap();
        assert_eq!(found.len(), 1);
        assert!(found[0].lossy);
        assert_eq!(found[0].rel, "\u{FFFD}a.png");
        assert!(found[0].opened, "its real path opens");
    }

    /// `output\sub\x.png` and `elsewhere\x.png` under a temp folder, the output folder's
    /// canonical path as a watch keeps it, and the scan's `sub/x.png`.
    fn source_rig() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf, OutputFile) {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("output");
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir_all(out.join("sub")).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(out.join("sub").join("x.png"), b"inside").unwrap();
        std::fs::write(elsewhere.join("x.png"), b"outside").unwrap();
        let kept = resolve_output(&out).unwrap().folder;
        let found = scan_output(&out, |_| true).unwrap();
        let file = found.iter().find(|f| f.rel == "sub/x.png").unwrap().clone();
        (dir, out, kept, elsewhere, file)
    }

    #[test] // spec: CORE-179, ARCH-060
    fn open_source_opens_the_listed_file() {
        use std::io::Read as _;
        let (_dir, _, kept, _, file) = source_rig();
        let Source::Opened(mut handle) = open_source(&kept, &file).unwrap() else {
            panic!("the listed file is opened");
        };
        let mut bytes = Vec::new();
        handle.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"inside");
    }

    #[test] // spec: CORE-179, ARCH-060
    fn open_source_calls_a_path_through_a_swapped_in_junction_outside() {
        let (_dir, out, kept, elsewhere, file) = source_rig();
        // The folder becomes a junction to a folder outside: the same path leads outside.
        std::fs::rename(out.join("sub"), out.join("sub_old")).unwrap();
        crate::fs::create_junction(&out.join("sub"), &elsewhere).unwrap();
        assert!(matches!(
            open_source(&kept, &file).unwrap(),
            Source::Outside
        ));
        // A link at the path itself is refused.
        let linked = scan_output(&out, |_| true).unwrap();
        let link = linked.iter().find(|f| f.rel == "sub").unwrap();
        assert!(link.link);
        assert!(matches!(open_source(&kept, link).unwrap(), Source::Refused));
    }

    #[test] // spec: CORE-179, ARCH-060
    fn open_source_calls_a_file_outside_once_the_root_itself_is_swapped() {
        let (dir, out, kept, elsewhere, _) = source_rig();
        // The output folder itself swapped for a junction after the start: what is listed
        // through it is outside the canonical path kept, even though the configured path now
        // leads there.
        std::fs::rename(&out, dir.path().join("output_old")).unwrap();
        crate::fs::create_junction(&out, &elsewhere).unwrap();
        let through = scan_output(&out, |_| true).unwrap();
        let x = through.iter().find(|f| f.rel == "x.png").unwrap();
        assert!(matches!(open_source(&kept, x).unwrap(), Source::Outside));
    }

    #[test] // spec: CORE-179
    fn open_source_calls_a_missing_or_replaced_file_gone() {
        let (_dir, out, kept, _, file) = source_rig();
        let path = out.join("sub").join("x.png");
        // Another file under the listed name (a save that replaced it): gone, not refused.
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, b"inside").unwrap();
        assert!(matches!(open_source(&kept, &file).unwrap(), Source::Gone));
        // So is a file the scan didn't open for its id, and no file at all.
        let unopened = scan_output(&out, |_| false).unwrap();
        assert!(matches!(
            open_source(&kept, &unopened[0]).unwrap(),
            Source::Gone
        ));
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(open_source(&kept, &file).unwrap(), Source::Gone));
    }

    /// Sets `path`'s attributes to `attributes`.
    fn set_attributes(path: &Path, attributes: u32) {
        use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, SetFileAttributesW};
        let w: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(path.as_os_str())
            .chain(Some(0))
            .collect();
        // SAFETY: `w` is NUL-terminated and outlives the call.
        unsafe {
            SetFileAttributesW(
                windows::core::PCWSTR(w.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(attributes),
            )
        }
        .unwrap();
    }

    #[test] // spec: CORE-179
    fn open_source_never_reads_a_cloud_only_file() {
        use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_OFFLINE};
        let (_dir, out, kept, _, file) = source_rig();
        let path = out.join("sub").join("x.png");
        set_attributes(&path, FILE_ATTRIBUTE_OFFLINE.0);
        // The scan's attribute-only identity already shows it; open_source says so too.
        let listed = scan_output(&out, |_| true).unwrap();
        let listed = listed.iter().find(|f| f.rel == "sub/x.png").unwrap();
        assert!(listed.identity.is_cloud_placeholder());
        assert!(matches!(
            open_source(&kept, listed).unwrap(),
            Source::CloudOnly
        ));
        // Local again: opened.
        set_attributes(&path, FILE_ATTRIBUTE_NORMAL.0);
        assert!(matches!(
            open_source(&kept, &file).unwrap(),
            Source::Opened(_)
        ));
    }

    #[test] // spec: CORE-179
    fn open_source_looks_for_placeholder_bits_before_any_data_access_open() {
        use std::os::windows::fs::OpenOptionsExt as _;
        use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_OFFLINE;
        let (_dir, out, kept, _, file) = source_rig();
        let path = out.join("sub").join("x.png");
        set_attributes(&path, FILE_ATTRIBUTE_OFFLINE.0);
        // Held with no sharing: any open for its data now fails with a sharing violation,
        // while an attribute-only open still succeeds.
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(
            open_read_no_follow(&path).is_err(),
            "a data-access open fails"
        );
        assert!(
            matches!(open_source(&kept, &file).unwrap(), Source::CloudOnly),
            "cloud-only from the attribute-only look, with no data-access open"
        );
        drop(held);
    }

    #[test] // spec: CORE-179
    fn a_linked_output_folder_resolves_to_its_target_once() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("elsewhere-out");
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(target.join("a.png"), b"aa").unwrap();
        let out = dir.path().join("output");
        crate::fs::create_junction(&out, &target).unwrap();
        crate::fs::create_junction(&target.join("inner"), &elsewhere).unwrap();
        let real = crate::paths::strip_verbatim(&std::fs::canonicalize(&target).unwrap());
        let resolved = resolve_output(&out).unwrap();
        assert_eq!(resolved.folder, real);
        assert_eq!(resolved.key, folder_key(&target));
        assert_eq!(
            resolved.identity.map(|id| id.file_id),
            Some(identity(&target).unwrap().file_id)
        );
        // The resolved folder is watched and listed; a link below it is still a link.
        let (watch, _rx) = OutputWatch::start(&resolved.folder).unwrap();
        drop(watch);
        let found = scan_output(&resolved.folder, |_| true).unwrap();
        let rels: Vec<(&str, bool)> = found.iter().map(|f| (f.rel.as_str(), f.link)).collect();
        assert_eq!(rels, [("a.png", false), ("inner", true)]);
        // A plain folder is its canonical path; one that doesn't exist yet is as given.
        assert_eq!(resolve_output(&target).unwrap().folder, real);
        let missing = dir.path().join("missing");
        let none = resolve_output(&missing).unwrap();
        assert_eq!((none.folder, none.identity), (missing, None));
        // A link whose target is gone is never resolved, nor read through.
        let dangling = dir.path().join("dangling");
        let gone = dir.path().join("gone");
        std::fs::create_dir_all(&gone).unwrap();
        crate::fs::create_junction(&dangling, &gone).unwrap();
        std::fs::remove_dir(&gone).unwrap();
        assert!(resolve_output(&dangling).is_err());
    }

    #[test] // spec: CORE-179, ARCH-060
    fn the_root_check_sees_a_swapped_or_recreated_output_folder() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("output");
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        let root = resolve_output(&out).unwrap();
        assert!(root.unchanged(&out), "nothing changed");
        // Swapped for a junction: the path is a reparse point now.
        std::fs::rename(&out, dir.path().join("output_old")).unwrap();
        crate::fs::create_junction(&out, &elsewhere).unwrap();
        assert!(!root.unchanged(&out), "a link at the kept path");
        // Removed: a change; made again at the same path: another directory, a change.
        std::fs::remove_dir(&out).unwrap();
        assert!(!root.unchanged(&out), "gone");
        std::fs::create_dir_all(&out).unwrap();
        assert!(!root.unchanged(&out), "another directory at the path");
        // Resolved again, it is the same folder by path (the seed's key), with a new identity.
        let again = resolve_output(&out).unwrap();
        assert_eq!(again.key, root.key);
        assert_ne!(again.identity, root.identity);
        assert!(again.unchanged(&out));
        // The configured folder resolving elsewhere (now a link to `elsewhere`) is a change,
        // even with the kept folder itself in place.
        let configured = dir.path().join("configured");
        crate::fs::create_junction(&configured, &out).unwrap();
        let linked = resolve_output(&configured).unwrap();
        assert!(linked.unchanged(&configured));
        std::fs::remove_dir(&configured).unwrap();
        crate::fs::create_junction(&configured, &elsewhere).unwrap();
        assert!(!linked.unchanged(&configured), "resolves elsewhere now");
        // A folder that was missing at the start: unchanged while missing, a change once made.
        let later = dir.path().join("later");
        let missing = resolve_output(&later).unwrap();
        assert!(missing.unchanged(&later));
        std::fs::create_dir_all(&later).unwrap();
        assert!(!missing.unchanged(&later));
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
