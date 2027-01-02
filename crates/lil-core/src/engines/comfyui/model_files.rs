//! Which model files stand in ComfyUI's folders of a kind, and what is known of each (CORE-130;
//! Appendix H "Model profiles", PFP-R11): [`shelf`] looks at the folders and at the cached hashes
//! and opens no file; [`hash_file`] reads one file and keeps its hash where the inventory finds
//! it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use lil_platform::fs::{FileIdentity, SystemProbe};

use super::hash_cache::{by_identity, known_row, read_rows, write_rows};
use super::inventory::{Cancelled, read_model};
use super::model_folders::{kind_below_models, model_folders};
use super::model_walk::{identity_key, same_file, walk};
use crate::state::{StateDb, StateError};

/// A model file in one of ComfyUI's folders of a kind.
#[derive(Debug, Clone)]
pub struct ShelfFile {
    /// Its path below the folder, with `\`, as ComfyUI lists it.
    pub name: String,
    pub size: u64,
    /// `None` until something has read the file.
    pub sha256: Option<String>,
    /// ComfyUI loads another file under this name, from a folder that comes first.
    pub hidden: bool,
    /// Its content is only in the cloud: reading it would download it.
    pub in_cloud: bool,
    path: PathBuf,
    id: FileIdentity,
}

/// What stands in ComfyUI's folders ([`shelf`]).
#[derive(Debug, Default)]
pub struct Shelf {
    kinds: HashMap<String, Vec<ShelfFile>>,
    /// Whether every folder that may hold a model could be read: when not, a file that isn't
    /// here may still be there.
    pub all_read: bool,
}

impl Shelf {
    /// The files of `kind`, folder by folder in ComfyUI's order. `kind` may be the name of one
    /// of the root's folders (`clip`).
    pub fn of_kind(&self, kind: &str) -> &[ShelfFile] {
        self.kinds
            .get(kind_below_models(kind))
            .map_or(&[], Vec::as_slice)
    }
}

/// The files of `kinds` in the folders of the ComfyUI in `root` with the command line `args`
/// ([`crate::engines::Engines::model_args`]), with the hashes `db` knows. No file is opened to
/// be read.
///
/// # Errors
/// The cached hashes can't be read.
pub async fn shelf(
    root: &Path,
    args: Vec<String>,
    kinds: &[&str],
    db: &StateDb,
) -> Result<Shelf, StateError> {
    let cached = read_rows(db).await?;
    let root = root.to_path_buf();
    let kinds: HashSet<String> = kinds
        .iter()
        .map(|kind| kind_below_models(kind).to_string())
        .collect();
    // Somebody else's file never stops the core: after a panic nothing counts as read.
    let looked = tokio::task::spawn_blocking(move || look(&root, &args, &kinds)).await;
    let mut shelf = looked.unwrap_or_default();
    let by_identity = by_identity(&cached);
    for file in shelf.kinds.values_mut().flatten() {
        let path = file.path.display().to_string();
        file.sha256 = known_row(&cached, &by_identity, &path, &file.id).map(|row| row.3.clone());
    }
    Ok(shelf)
}

/// [`shelf`] without the hashes.
fn look(root: &Path, args: &[String], kinds: &HashSet<String>) -> Shelf {
    let folders = model_folders(root, args);
    let mut out = Shelf {
        kinds: HashMap::new(),
        all_read: folders.unread.is_empty(),
    };
    // By kind and name (any case), the file ComfyUI loads.
    let mut first: HashMap<(String, String), String> = HashMap::new();
    for folder in folders.folders {
        if !kinds.contains(&folder.kind) {
            continue;
        }
        let walked = walk(&folder.dir, &SystemProbe);
        out.all_read &= walked.unreadable.is_empty();
        for found in walked.files {
            let this = same_file(&found);
            let hidden = match first.get(&(folder.kind.clone(), found.rel.to_lowercase())) {
                // The same file through a link.
                Some(shown) if *shown == this => continue,
                Some(_) => true,
                None => {
                    first.insert((folder.kind.clone(), found.rel.to_lowercase()), this);
                    false
                }
            };
            let files = out.kinds.entry(folder.kind.clone()).or_default();
            files.push(ShelfFile {
                name: found.rel,
                size: found.id.size,
                sha256: None,
                hidden,
                in_cloud: found.id.is_cloud_placeholder(),
                path: found.abs,
                id: found.id,
            });
        }
    }
    out
}

/// Why [`hash_file`] has no hash.
#[derive(Debug)]
pub enum HashError {
    Cancelled,
    /// The file can't be read.
    Unreadable,
    /// The hash can't be kept.
    State(StateError),
}

/// The SHA-256 of `file`, read now and kept in `db` with its family, so the inventory doesn't
/// read the file again. `cancelled` is asked before each chunk.
///
/// # Errors
/// [`HashError`].
pub async fn hash_file(
    file: &ShelfFile,
    db: &StateDb,
    cancelled: Cancelled,
) -> Result<String, HashError> {
    let path = file.path.clone();
    let read = tokio::task::spawn_blocking(move || {
        read_model(&SystemProbe, &path, true, cancelled.as_ref())
    });
    let (family, sha256) = match read.await {
        Ok(Ok((family, Some(sha256)))) => (family, sha256),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::Interrupted => {
            return Err(HashError::Cancelled);
        }
        _ => return Err(HashError::Unreadable),
    };
    let row = (
        file.id.size,
        file.id.last_write,
        identity_key(&file.id).unwrap_or_default(),
        sha256.clone(),
        family.clone().flatten(),
        family.is_some(),
    );
    let path = file.path.display().to_string();
    write_rows(db, vec![(path, row)], Vec::new())
        .await
        .map_err(HashError::State)?;
    Ok(sha256)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use lil_testkit::files::{sha256_bytes, write_file};

    use super::*;
    use crate::state::StateScope;

    /// The only VAE below `root`, with its hash when `db` knows it.
    async fn vae(root: &Path, db: &StateDb) -> ShelfFile {
        let shelf = shelf(root, Vec::new(), &["vae"], db).await.unwrap();
        shelf.of_kind("vae")[0].clone()
    }

    /// A cancel ends the reading of a file at its next chunk, not at its end, and the file counts
    /// as unread; the next reading reads it whole.
    #[tokio::test] // spec: PFP-R7
    async fn a_cancel_ends_the_reading_of_a_file_and_leaves_it_unread() {
        let dir = tempfile::tempdir().unwrap();
        let (root, content) = (dir.path(), vec![7; 8 << 20]);
        write_file(&root.join("models/vae/pixels.safetensors"), &content);
        let db = root.join("state.db");
        let db = StateDb::open(&db, StateScope::Suite, Arc::new(|_: &str| {})).unwrap();

        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        let cancelled = Arc::new(move || count.fetch_add(1, Ordering::SeqCst) >= 2);
        let read = hash_file(&vae(root, &db).await, &db, cancelled).await;
        assert!(matches!(read, Err(HashError::Cancelled)), "{read:?}");
        assert_eq!(asked.load(Ordering::SeqCst), 3, "it read on");
        assert_eq!(vae(root, &db).await.sha256, None);

        let read = hash_file(&vae(root, &db).await, &db, Arc::new(|| false)).await;
        assert_eq!(read.unwrap(), sha256_bytes(&content));
        assert_eq!(vae(root, &db).await.sha256, Some(sha256_bytes(&content)));
        db.close();
    }
}
