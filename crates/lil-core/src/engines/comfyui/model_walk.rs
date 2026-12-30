//! The walk below ComfyUI's model folders (CORE-130): which model files there are, with their
//! identity, and which of two with one name ComfyUI loads (`walk_all`). Nothing is opened to
//! read here; [`super::inventory`] hashes what the walk finds.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use lil_platform::fs::{FileIdentity, Probe};
use lil_schema::hex;

use super::graph::is_model_file;
use super::model_folders::{ModelFolders, kind_below_models};
use super::model_unread::{Unread, UnreadKind};

/// How deep below `models\` the walk goes (a linked folder that loops ends there).
pub const MAX_DEPTH: usize = 12;

/// One file found by the walk.
pub(super) struct Found {
    pub abs: PathBuf,
    /// [`super::inventory::ModelFile::path`]; [`walk`] gives it below the folder it walks.
    pub rel: String,
    /// The extra folder it is in; `None` below `<root>\models`.
    pub dir: Option<PathBuf>,
    pub hidden: bool,
    pub id: FileIdentity,
}

/// What a walk found: the model files, and the folders and model files it could not read or that
/// are away (a folder's cached rows are kept: it may be back next time).
#[derive(Default)]
pub(super) struct Walked {
    pub files: Vec<Found>,
    pub unreadable: Vec<Unread>,
}

/// Every model file below `models_dir`, then those of `folders`' extra folders, named
/// `<kind>\<path below the folder>`:
///
/// - What is below `models_dir` is listed as it stands there, known to ComfyUI or not.
/// - Of the files with one kind and name, all but the one in the first folder are hidden. A
///   file counts once in a kind: an extra one that is the first one itself, reached through a
///   link, is left out.
/// - An extra folder that is one of the root's by another name lists nothing more, but gives
///   that one its place in the order.
pub(super) fn walk_all(models_dir: &Path, folders: &ModelFolders, probe: &dyn Probe) -> Walked {
    let mut out = walk(models_dir, probe);
    // The files of each of the root's folders, by its kind and what the folder really is.
    let mut tops: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, file) in out.files.iter().enumerate() {
        if let Some((top, _)) = file.rel.split_once('\\') {
            tops.entry(top).or_default().push(i);
        }
    }
    let mut own: HashMap<(String, String), Vec<usize>> = HashMap::new();
    for (top, files) in tops {
        let kind = kind_below_models(top).to_string();
        let key = folder_key(&models_dir.join(top), probe);
        own.entry((kind, key)).or_default().extend(files);
    }
    // By kind and name (any case), the first file, as `same_file` tells it.
    let mut first: HashMap<(String, String), String> = HashMap::new();
    for folder in &folders.folders {
        let key = (folder.kind.clone(), folder_key(&folder.dir, probe));
        if let Some(files) = own.get(&key) {
            for &i in files {
                let file = &mut out.files[i];
                let name = file.rel.split_once('\\').map_or("", |(_, name)| name);
                let (name, this) = ((folder.kind.clone(), name.to_lowercase()), same_file(file));
                file.hidden = *first.entry(name).or_insert_with(|| this.clone()) != this;
            }
            continue;
        }
        let is_own = folder.dir.parent() == Some(models_dir)
            && folder
                .dir
                .file_name()
                .is_some_and(|name| kind_below_models(&name.to_string_lossy()) == folder.kind);
        if is_own {
            // Empty, not there, or a link to another of the root's folders, listed under that.
            continue;
        }
        let extra = walk(&folder.dir, probe);
        out.unreadable.extend(extra.unreadable);
        for mut file in extra.files {
            let name = (folder.kind.clone(), file.rel.to_lowercase());
            let this = same_file(&file);
            match first.get(&name) {
                Some(shown) if *shown == this => continue,
                Some(_) => file.hidden = true,
                None => {
                    first.insert(name, this);
                }
            }
            file.rel = format!("{}\\{}", folder.kind, file.rel);
            file.dir = Some(folder.dir.clone());
            out.files.push(file);
        }
    }
    out
}

/// What tells `file` from every other one, past links: its volume and FileId, else its resolved
/// path.
pub(super) fn same_file(file: &Found) -> String {
    identity_key(&file.id).unwrap_or_else(|| resolved_key(&file.abs))
}

/// What tells the folder at `path` from every other one, past links: its volume and FileId,
/// else its resolved path.
pub(super) fn folder_key(path: &Path, probe: &dyn Probe) -> String {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    probe
        .identity(&resolved)
        .ok()
        .and_then(|id| identity_key(&id))
        .unwrap_or_else(|| resolved_key(path))
}

/// Where `path` really is, for comparing.
fn resolved_key(path: &Path) -> String {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    resolved.display().to_string().to_lowercase()
}

/// Every model file below `dir`, with its identity; one without is among the unreadable.
/// Each folder is walked once ([`folder_key`]), so a linked folder that loops, or two links to
/// one folder, list each file once.
pub(super) fn walk(dir: &Path, probe: &dyn Probe) -> Walked {
    let mut out = Walked::default();
    let mut visited: HashSet<String> = HashSet::new();
    let mut stack: Vec<(PathBuf, String, usize)> = vec![(dir.to_path_buf(), String::new(), 0)];
    while let Some((at, rel, depth)) = stack.pop() {
        if !visited.insert(folder_key(&at, probe)) {
            continue;
        }
        let entries = match probe.read_dir(&at) {
            Ok(entries) => entries,
            Err(e) => {
                out.unreadable.extend(Unread::folder(at, &e));
                continue;
            }
        };
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = at.join(&name);
            let rel_path = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}\\{name}")
            };
            // Follows a linked folder (model folders are often junctions to other drives).
            if path.is_dir() {
                if depth < MAX_DEPTH {
                    stack.push((path, rel_path, depth + 1));
                }
                continue;
            }
            if !is_model_file(&name) {
                continue;
            }
            match probe.identity(&path) {
                Ok(id) => out.files.push(Found {
                    abs: path,
                    rel: rel_path,
                    dir: None,
                    hidden: false,
                    id,
                }),
                Err(e) => out.unreadable.push(Unread {
                    path,
                    kind: UnreadKind::File,
                    why: Some(e.to_string()),
                }),
            }
        }
    }
    out
}

/// `<volume serial>-<FileId>` (hex): what identifies a file or folder across links, `None`
/// without a FileId.
pub(super) fn identity_key(id: &FileIdentity) -> Option<String> {
    id.file_id
        .map(|f| format!("{:016x}-{}", id.volume_serial, hex(&f)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(volume_serial: u64, file_id: Option<[u8; 16]>) -> FileIdentity {
        FileIdentity {
            volume_serial,
            file_id,
            size: 1,
            last_write: 1,
            change_time: None,
            attributes: 0,
        }
    }

    /// The cached-hash and folder identity is the volume serial plus the FileId: one FileId on
    /// two volumes is two files, so a hash is never reused across volumes, and a file without a
    /// FileId has no identity.
    #[test] // spec: CORE-130
    fn identity_is_the_volume_serial_and_the_file_id() {
        let f = Some([7u8; 16]);
        assert_eq!(identity_key(&id(1, f)), identity_key(&id(1, f)));
        assert_ne!(identity_key(&id(1, f)), identity_key(&id(2, f)));
        assert_ne!(
            identity_key(&id(1, f)),
            identity_key(&id(1, Some([8u8; 16])))
        );
        assert_eq!(identity_key(&id(1, None)), None);
    }
}
