//! What a workspace has of a dead job's pictures already, so none comes in twice.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::DeadJob;
use crate::engines::comfyui::salvage::{Stays, sha256_file};
use crate::pipeline::candidate::read_manifest;
use crate::store::{Store, fsops};

/// What the workspace has of a job's pictures already.
pub(super) struct Known {
    /// The SHA-256 of every file in a run of the job's asset.
    in_runs: HashSet<String>,
    /// The workspace's staging folder.
    staging: PathBuf,
}

impl Known {
    pub(super) async fn of(store: &Store, job: &DeadJob) -> Known {
        let mut in_runs = HashSet::new();
        // Of an asset that can't be read nothing is known, and its pictures come in.
        if let Some(path) = &job.manifest
            && let Ok(Some(manifest)) = read_manifest(store, path).await
        {
            let runs = manifest.view().candidate_runs;
            in_runs.extend(
                runs.into_iter()
                    .flat_map(|r| r.files)
                    .filter_map(|f| f.sha256),
            );
        }
        Known {
            in_runs,
            staging: store.staging_root(),
        }
    }

    /// Whether the output `name` of ComfyUI's folder `root` is to be copied. One that a run has
    /// stays in both places. Of one that a dead core had copied already, ComfyUI's is removed here;
    /// when it can't be, it goes to `left`.
    pub(super) fn is_new(&self, root: &Path, name: &str, left: &mut Vec<Stays>) -> bool {
        let staged = self.staged_as(name);
        if self.in_runs.is_empty() && staged.is_empty() {
            return true;
        }
        let file = root.join("output").join(name);
        // The copy says why it can't be read.
        let Ok(read) = sha256_file(&file) else {
            return true;
        };
        if self.in_runs.contains(&read.1) {
            return false;
        }
        let same = |copy: &PathBuf| sha256_file(copy).is_ok_and(|copy| copy == read);
        if !staged.iter().any(same) {
            return true;
        }
        let removed = fsops::remove_engine_file(root, &file);
        left.extend(removed.err().map(Stays::Failed));
        false
    }

    /// The files called `name` in the folders of the staging folder.
    fn staged_as(&self, name: &str) -> Vec<PathBuf> {
        let handles = std::fs::read_dir(lil_platform::fs::long_path(&self.staging));
        let handles = handles.into_iter().flatten().filter_map(Result::ok);
        handles
            .map(|handle| self.staging.join(handle.file_name()).join(name))
            .filter(|file| lil_platform::fs::long_path(file).is_file())
            .collect()
    }
}
