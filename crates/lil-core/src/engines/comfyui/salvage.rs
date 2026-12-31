//! Where a `comfy.prompt` job's outputs land (Appendix F "ComfyUI client", ARCH-080): a staging
//! handle of the job's workspace, or `%LOCALAPPDATA%\LILITH\cache\jobs\<job_id>\` without
//! one; and the salvage of a lost prompt's outputs by the job's filename prefix (CORE-128,
//! QA-009). A ComfyUI-side copy is removed (through `fsops::remove_engine_file`, only below
//! `<root>\output`) only once its staged copy has been verified: the same size, and a SHA-256
//! read back from the staged file equal to the one taken from the source. What a job's earlier
//! attempts left there is removed by the same prefix once a job that keeps what was made ends
//! ([`remove_left_behind`]). Which job a file there is from, its name says ([`is_output_of`],
//! [`jobs_with_outputs`]).

use std::collections::{BTreeMap, HashSet};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use lil_platform::fs::{RetryClass, classify};
use lil_protocol::{ErrorBody, FileRef, codes};
use lil_schema::hex;
use sha2::{Digest as _, Sha256};

use crate::jobs::{JobCtx, JobId};
use crate::store::{FailPoints, STAGING_DIR, StagingHandle, Store, StoreError, fsops};

/// The folder a job's outputs are staged in.
#[derive(Debug, Clone)]
pub(crate) struct Staging {
    pub(crate) dir: PathBuf,
    /// `.lilith/staging/<handle>` for a workspace handle (artifact paths are workspace
    /// relative); `None` for the job cache (absolute paths).
    rel: Option<String>,
}

impl Staging {
    /// A new staging handle in the job's workspace, or the job's cache folder under
    /// `local_dir`.
    ///
    /// # Errors
    /// The store's (`workspace.read_only`, `store.io`, `store.disk_full`), or `store.io` for
    /// a cache folder that can't be made.
    pub(crate) async fn for_job(job: &JobCtx, local_dir: &Path) -> Result<Staging, ErrorBody> {
        match &job.workspace {
            Some(open) => Staging::in_workspace(&open.store)
                .await
                .map_err(|e| e.to_error(&job.trace_id)),
            None => {
                let dir = local_dir.join("cache").join("jobs").join(job.id.as_str());
                let made = dir.clone();
                tokio::task::spawn_blocking(move || fsops::ensure_dir(&made))
                    .await
                    .map_err(std::io::Error::other)
                    .and_then(|r| r)
                    .map_err(|e| {
                        ErrorBody::new(
                            &codes::STORE_IO,
                            format!(
                                "The job's output folder can't be made ({e}): {}",
                                dir.display()
                            ),
                            job.trace_id.clone(),
                        )
                    })?;
                Ok(Staging { dir, rel: None })
            }
        }
    }

    /// A new staging handle of a workspace.
    ///
    /// # Errors
    /// The store's (`workspace.read_only`, `store.io`, `store.disk_full`).
    pub(crate) async fn in_workspace(store: &Store) -> Result<Staging, StoreError> {
        let handle = store.staging_handle().await?;
        Ok(Staging {
            rel: Some(format!("{STAGING_DIR}/{}", handle.id)),
            dir: handle.dir,
        })
    }

    /// Gives the handle back to its workspace's `store`: nothing is staged in it any more. Files in
    /// it are listed as orphans from now on. The job cache is left as it is.
    pub(crate) async fn let_go(self, store: &Arc<Store>) {
        let Some(rel) = self.rel else {
            return;
        };
        let id = rel.rsplit('/').next().unwrap_or_default().to_string();
        store.let_go(StagingHandle { id, dir: self.dir }).await;
    }

    /// The artifact of the staged file `name`.
    pub(crate) fn file_ref(&self, name: &str, sha256: &str) -> FileRef {
        let path = match &self.rel {
            Some(rel) => format!("{rel}/{name}"),
            None => self.dir.join(name).display().to_string(),
        };
        FileRef {
            path,
            sha256: Some(sha256.to_string()),
        }
    }
}

/// `(size, sha256)` of the file at `path`, read from disk.
pub(crate) fn sha256_file(path: &Path) -> std::io::Result<(u64, String)> {
    let mut file = std::fs::File::open(lil_platform::fs::long_path(path))?;
    let mut hash = Sha256::new();
    let mut size = 0u64;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        size += n as u64;
    }
    Ok((size, hex(&hash.finalize())))
}

/// What a salvage did.
#[derive(Debug, Default)]
pub(crate) struct Salvaged {
    /// The staged files.
    pub(crate) files: Vec<FileRef>,
    /// Why each file that is still in ComfyUI's folder is.
    pub(crate) left: Vec<Stays>,
}

/// Why a salvaged job's file stays in ComfyUI's folder.
#[derive(Debug)]
pub(crate) enum Stays {
    /// Somebody still writes to it.
    Written,
    /// It can't be copied, its copy doesn't match, or it can't be removed (its copy is good then).
    Failed(io::Error),
}

/// Copies every file directly in `<root>\output` whose name starts with `prefix` into
/// `staging`, verifies each copy against its source, and removes the source once it matches.
/// One that can't be copied or doesn't match is left where it is (and its staged copy removed).
pub(crate) async fn salvage(root: &Path, prefix: &str, staging: &Staging) -> Salvaged {
    let (output, prefix) = (root.join("output"), prefix.to_string());
    let names = tokio::task::spawn_blocking(move || files_named(&output, &prefix))
        .await
        .unwrap_or_default();
    salvage_files(root, names, staging, &FailPoints::none()).await
}

/// [`salvage`] of the files `names` of `<root>\output`. The fail point `jobs.after_rescue_copy` of
/// `failpoints` comes between a verified copy and the removal of its source.
pub(crate) async fn salvage_files(
    root: &Path,
    names: Vec<String>,
    staging: &Staging,
    failpoints: &Arc<FailPoints>,
) -> Salvaged {
    let (root, dir, failpoints) = (root.to_path_buf(), staging.dir.clone(), failpoints.clone());
    let done =
        tokio::task::spawn_blocking(move || salvage_blocking(&root, names, &dir, &failpoints));
    let (files, left) = done.await.unwrap_or_default();
    let files = files
        .into_iter()
        .map(|(name, sha256)| staging.file_ref(&name, &sha256))
        .collect();
    Salvaged { files, left }
}

/// The names (lower-cased) already in the staging folder `dir`: a job's cache folder is
/// reused when a later core run takes the job up (ruling P3-R21), and a copy a dead run left
/// there keeps its name. None when it can't be listed.
pub(crate) fn names_in(dir: &Path) -> HashSet<String> {
    std::fs::read_dir(lil_platform::fs::long_path(dir))
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().to_ascii_lowercase())
                .collect()
        })
        .unwrap_or_default()
}

/// `name`, or `<n>_<name>` with the first `n` from 2 that `taken` doesn't hold (names compare
/// without case, as Windows does); the name returned is added to `taken`.
pub(crate) fn free_name(taken: &mut HashSet<String>, name: &str) -> String {
    let mut chosen = name.to_string();
    let mut n = 1;
    while !taken.insert(chosen.to_ascii_lowercase()) {
        n += 1;
        chosen = format!("{n}_{name}");
    }
    chosen
}

/// The names of the files directly in `output`, sorted.
fn files_in(output: &Path) -> io::Result<Vec<String>> {
    let entries = std::fs::read_dir(lil_platform::fs::long_path(output))?;
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    Ok(names)
}

/// The files directly in `output` whose name starts with `prefix`, sorted; none when it can't be
/// listed.
fn files_named(output: &Path, prefix: &str) -> Vec<String> {
    let mut names = files_in(output).unwrap_or_default();
    names.retain(|n| n.starts_with(prefix));
    names
}

/// Whether `name` is an output of the job whose prefix is `prefix`: ComfyUI's nodes add `_<number>`
/// to the prefix. A name that goes on in any other way is another job's, whose prefix begins with
/// this one, or no output at all.
fn is_output_of(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix)
        .and_then(|rest| rest.strip_prefix('_'))
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// The files directly in `<root>\output`, sorted. ComfyUI makes that folder with its first output,
/// so there are none while it isn't there.
fn outputs(root: &Path) -> io::Result<Vec<String>> {
    match files_in(&root.join("output")) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        names => names,
    }
}

/// The outputs of the job of `prefix` directly in `<root>\output`, sorted.
///
/// # Errors
/// The folder can't be listed.
pub(crate) fn outputs_of(root: &Path, prefix: &str) -> io::Result<Vec<String>> {
    let mut names = outputs(root)?;
    names.retain(|n| is_output_of(n, prefix));
    Ok(names)
}

/// The jobs that have outputs directly in `<root>\output`, whichever workspace's they are, each
/// with how many.
///
/// # Errors
/// The folder can't be listed.
pub(crate) fn jobs_with_outputs(root: &Path) -> io::Result<BTreeMap<JobId, usize>> {
    let mut jobs = BTreeMap::new();
    for name in outputs(root)? {
        if let Some(job) = job_of(&name) {
            *jobs.entry(job).or_default() += 1;
        }
    }
    Ok(jobs)
}

/// The job that `name`, a file in ComfyUI's output folder, is an output of: the way back from
/// [`job_prefix`](super::handler::job_prefix).
fn job_of(name: &str) -> Option<JobId> {
    let id = name.strip_prefix("lil_")?.get(..16)?;
    let hex = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
    (id.bytes().all(hex) && is_output_of(name, &format!("lil_{id}_")))
        .then(|| JobId(format!("j_{id}")))
}

/// Removes `file`, a copy below `<root>\output`; `refused` is what the log says when it stays.
fn remove_copy(root: &Path, file: &Path, refused: &str) -> io::Result<()> {
    fsops::remove_engine_file(root, file).inspect_err(|e| {
        tracing::warn!(file = %file.display(), error = %e, "{refused}");
    })
}

/// Removes the files that attempts of the job of `prefix` left directly in `<root>\output`, but
/// not those of `keep`, the files its last attempt made.
pub(crate) async fn remove_left_behind(root: &Path, prefix: &str, keep: HashSet<String>) {
    let (root, prefix) = (root.to_path_buf(), prefix.to_string());
    let _ = tokio::task::spawn_blocking(move || remove_left_blocking(&root, &prefix, &keep)).await;
}

fn remove_left_blocking(root: &Path, prefix: &str, keep: &HashSet<String>) {
    let output = root.join("output");
    for name in outputs_of(root, prefix).unwrap_or_default() {
        if !keep.contains(&name) {
            let left = "an output an earlier attempt left in ComfyUI's folder could not be removed";
            let _ = remove_copy(root, &output.join(&name), left);
        }
    }
}

/// Staged names, each with its SHA-256, and why each file that stays does.
type Staged = (Vec<(String, String)>, Vec<Stays>);

fn salvage_blocking(root: &Path, names: Vec<String>, dir: &Path, points: &FailPoints) -> Staged {
    let output = root.join("output");
    // A dead run's copy in a reused cache folder stays; the salvaged one goes beside it.
    let mut taken = names_in(dir);
    let (mut salvaged, mut left) = Staged::default();
    for name in names {
        let staged = free_name(&mut taken, &name);
        let src = output.join(&name);
        match copy_verified(&src, dir, &staged) {
            Ok(sha256) => {
                salvaged.push((staged, sha256));
                let why = "a salvaged output's ComfyUI copy could not be removed";
                let removed = points
                    .hit("jobs.after_rescue_copy")
                    .and_then(|()| remove_copy(root, &src, why));
                left.extend(removed.err().map(Stays::Failed));
            }
            // Whoever writes to it lets others read it, as ComfyUI does.
            Err(e)
                if classify(&e) == RetryClass::SharingViolation
                    && std::fs::File::open(lil_platform::fs::long_path(&src)).is_ok() =>
            {
                left.push(Stays::Written);
            }
            Err(e) => {
                tracing::warn!(file = %src.display(), error = %e, "an output could not be salvaged; it stays in ComfyUI's folder");
                left.push(Stays::Failed(e));
            }
        }
    }
    (salvaged, left)
}

/// Copies `src` into the staging folder `dir` as `name` and reads both back; the SHA-256 they
/// share. Nobody can write to `src` meanwhile: while somebody does, it isn't copied.
fn copy_verified(src: &Path, dir: &Path, name: &str) -> io::Result<String> {
    let _unchanged = fsops::open_read_denying_writes(src)?;
    let dst = dir.join(name);
    fsops::copy_new(src, &dst)?;
    let verified = match (sha256_file(src), sha256_file(&dst)) {
        (Ok(from), Ok(to)) if from == to => Ok(to.1),
        (Err(e), _) | (_, Err(e)) => Err(e),
        _ => Err(io::Error::other("the copy doesn't match")),
    };
    if verified.is_err() {
        let _ = fsops::discard_unverified(dir, &dst);
    }
    verified
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A salvage into a reused job cache folder (a P3-R21 take-up) puts the copy beside the
    /// dead run's (`2_<name>`), leaves that copy as it was, and removes ComfyUI's verified
    /// source.
    #[test] // spec: QA-009, CORE-128
    fn salvage_goes_beside_a_dead_runs_copy() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, dir) = (tmp.path().join("comfy"), tmp.path().join("cache"));
        let name = "lil_0123456789abcdef_00001_.png";
        for (at, bytes) in [
            (root.join("output").join(name), b"engine".as_slice()),
            (dir.join(name), b"dead run".as_slice()),
        ] {
            fsops::ensure_dir(at.parent().unwrap()).unwrap();
            fsops::write_file_atomic(&at, bytes).unwrap();
        }
        let names = files_named(&root.join("output"), "lil_0123456789abcdef_");
        let (got, left) = salvage_blocking(&root, names, &dir, &FailPoints::none());
        assert!(left.is_empty(), "{left:?}");
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].0, format!("2_{name}"));
        assert_eq!(std::fs::read(dir.join(name)).unwrap(), b"dead run");
        assert_eq!(
            std::fs::read(dir.join(format!("2_{name}"))).unwrap(),
            b"engine"
        );
        assert!(!root.join("output").join(name).exists());
    }

    /// What a job's earlier attempts left is removed by the job's prefix: not what its last
    /// attempt made, not the files of a job whose prefix begins with this one, not a file that
    /// only begins like an output, and nothing in a folder, linked or not.
    #[test]
    fn only_the_jobs_own_left_files_are_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("comfy");
        let output = root.join("output");
        let stay = [
            "lil_0123_4567__00001_.png",
            "lil_0123_4_00001_.png",
            "lil_0123__00003_.png",
            "lil_0123_notes.txt",
            "lil_01234__00001_.png",
            "lil_0123__00004_.dir\\lil_0123__00001_.png",
            "sub\\lil_0123__00001_.png",
        ];
        let left = ["lil_0123__00001_.png", "lil_0123__00002_.webp"];
        for name in stay.iter().chain(&left) {
            let at = output.join(name);
            fsops::ensure_dir(at.parent().unwrap()).unwrap();
            fsops::write_file_atomic(&at, b"x").unwrap();
        }
        let made = HashSet::from(["lil_0123__00003_.png".to_string()]);
        remove_left_blocking(&root, "lil_0123_", &made);
        for name in stay {
            assert!(output.join(name).exists(), "{name} stays");
        }
        for name in left {
            assert!(!output.join(name).exists(), "{name} is removed");
        }
    }

    /// A file is a job's output only with the job's whole prefix and a number after it.
    #[test] // spec: IMG-142
    fn a_job_is_known_by_the_names_of_its_outputs() {
        let job = Some(JobId("j_0123456789abcdef".to_string()));
        for name in [
            "lil_0123456789abcdef__00001_.png",
            "lil_0123456789abcdef__7.webp",
        ] {
            assert_eq!(job_of(name), job, "{name}");
        }
        for name in [
            "lil_0123456789abcdef_00001_.png",
            "lil_0123456789abcdef_4__00001_.png",
            "lil_0123456789abcdef__notes.txt",
            "lil_0123456789abcdef__",
            "lil_0123456789abcde__00001_.png",
            "lil_0123456789abcdef0__00001_.png",
            "lil_0123456789ABCDEF__00001_.png",
            "lil_0123456789abcdeg__00001_.png",
            "lil_0123456789abcd\u{e9}__00001_.png",
            "a_lil_0123456789abcdef__00001_.png",
            "ComfyUI_00001_.png",
        ] {
            assert_eq!(job_of(name), None, "{name}");
        }
        assert_eq!(
            job.map(|id| super::super::handler::job_prefix(&id)),
            Some("lil_0123456789abcdef_".to_string())
        );
    }
}
