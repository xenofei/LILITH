//! The walk below a model folder (CORE-130): which model files there are, with their identity.
//! Nothing is opened to read here; [`super::inventory`] hashes what the walk finds.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use lil_platform::fs::{FileIdentity, Probe};
use lil_schema::hex;

use super::graph::is_model_file;

/// How deep below `models\` the walk goes (a linked folder that loops ends there).
pub const MAX_DEPTH: usize = 12;

/// One file found by the walk.
pub(super) struct Found {
    pub abs: PathBuf,
    pub rel: String,
    pub id: FileIdentity,
}

/// What a walk found: the model files, and the folders it could not read (their cached rows
/// are kept: the folder may be back next time).
#[derive(Default)]
pub(super) struct Walked {
    pub files: Vec<Found>,
    pub unreadable: Vec<String>,
}

/// Every model file below `dir` (module docs), with its identity; unreadable entries are
/// logged and left out. Each folder is walked once, by its volume and FileId (else its resolved
/// path), so a linked folder
/// that loops, or two links to one folder, list each file once.
pub(super) fn walk(dir: &Path, probe: &dyn Probe) -> Walked {
    let mut out = Walked::default();
    let mut visited: HashSet<String> = HashSet::new();
    let mut stack: Vec<(PathBuf, String, usize)> = vec![(dir.to_path_buf(), String::new(), 0)];
    while let Some((at, rel, depth)) = stack.pop() {
        // The folder itself, past any link: its volume and FileId, else its resolved path.
        let resolved = std::fs::canonicalize(&at).unwrap_or_else(|_| at.clone());
        let key = probe
            .identity(&resolved)
            .ok()
            .and_then(|id| identity_key(&id))
            .unwrap_or_else(|| resolved.display().to_string().to_lowercase());
        if !visited.insert(key) {
            continue;
        }
        let Ok(entries) = probe.read_dir(&at) else {
            if depth > 0 {
                out.unreadable.push(at.display().to_string());
            }
            continue;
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
                    id,
                }),
                Err(e) => {
                    tracing::warn!(file = %path.display(), error = %e, "a model file can't be read")
                }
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
