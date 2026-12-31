//! The pictures that a core which died, or was stopped, left in ComfyUI's output folder (IMG-142,
//! CORE-128): they are brought into the workspace's staging folder, where they are orphans that
//! their owner puts to use or throws away.
//!
//! [`start`] looks once, when a workspace's jobs were recovered, for files that a picture job of
//! that workspace made ([`salvage::jobs_with_outputs`]); a job that worked, one that hasn't ended
//! and everybody else's files are left alone. ComfyUI may still draw for such a job, so it is asked
//! about the job's prompt first, every [`LOOK_EVERY`] until it is done with it. No engine is
//! started for that, and nobody waits for it.
//!
//! No picture comes in twice: one whose copy a dead core had finished is only removed from
//! ComfyUI's folder ([`Known`]). What can't be brought in stays there, is told as the workspace's
//! `core.upkeep_failed`, and is tried again at the next start.

use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::Duration;

use lil_protocol::codes;
use lil_protocol::words::counted;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::is_picture_job;
use crate::engines::Engines;
use crate::engines::comfyui::client::{ComfyError, RemoteState};
use crate::engines::comfyui::handler::job_prefix;
use crate::engines::comfyui::salvage::{self, Staging, Stays, sha256_file};
use crate::events::Op;
use crate::jobs::record::{self, JobRow};
use crate::jobs::{JobId, JobStatus};
use crate::pipeline::candidate::read_manifest;
use crate::store::{Store, StoreError, WsPath, fsops};
use crate::workspace::OpenWorkspace;

/// How often ComfyUI is asked whether it is done with a job's prompt.
const LOOK_EVERY: Duration = Duration::from_secs(5);

/// Brings the pictures of `open`'s dead jobs in, in a task of its own that ends with `stop` or when
/// the workspace closes. Nothing happens when it isn't known where ComfyUI's folder is.
pub fn start(engines: &Weak<Engines>, open: &Arc<OpenWorkspace>, stop: CancellationToken) {
    let root = engines.upgrade();
    let root = root.and_then(|e| e.comfy_config().and_then(|c| c.root.clone()));
    let Some(root) = root else {
        return;
    };
    let rescue = Rescue {
        engines: engines.clone(),
        open: Arc::downgrade(open),
        root,
        stop,
        stuck: Stuck::default(),
    };
    tokio::spawn(rescue.run());
}

struct Rescue {
    engines: Weak<Engines>,
    /// Weak, so a close of the workspace never waits for ComfyUI.
    open: Weak<OpenWorkspace>,
    /// ComfyUI's folder.
    root: PathBuf,
    stop: CancellationToken,
    stuck: Stuck,
}

/// A job whose pictures are to be brought in.
struct DeadJob {
    id: JobId,
    /// The prompt ComfyUI may still have.
    prompt: Option<String>,
    /// The manifest of the asset it drew for.
    manifest: Option<WsPath>,
}

impl DeadJob {
    fn new(id: JobId, row: JobRow) -> DeadJob {
        let manifest = row.project.zip(row.asset_id).and_then(|(project, asset)| {
            WsPath::parse(&format!(
                "projects/{project}/assets/{asset}/{asset}.manifest.json"
            ))
            .ok()
        });
        DeadJob {
            id,
            prompt: row.external_id.or(row.withdrawn_id),
            manifest,
        }
    }
}

impl Rescue {
    async fn run(mut self) {
        let Some(mut jobs) = self.jobs().await else {
            return;
        };
        let mut waits = false;
        loop {
            let mut later = Vec::new();
            let told = self.stuck.jobs.clone();
            for job in jobs {
                if !self.is_over(&job).await {
                    later.push(job);
                    continue;
                }
                let Some(open) = self.open.upgrade() else {
                    return;
                };
                if !self.bring_in(&open.store, &job).await {
                    later.push(job);
                }
            }
            if self.stuck.jobs != told
                && !self.stuck.jobs.is_empty()
                && let Some(open) = self.open.upgrade()
            {
                self.stuck.tell(&open.store);
            }
            if later.is_empty() {
                break;
            }
            if !waits {
                waits = true;
                tracing::info!(
                    jobs = later.len(),
                    "ComfyUI isn't done with jobs of an earlier core run; their pictures are brought in once it is"
                );
            }
            tokio::select! {
                () = self.stop.cancelled() => return,
                () = tokio::time::sleep(LOOK_EVERY) => {}
            }
            if self.open.strong_count() == 0 {
                return;
            }
            jobs = later;
        }
        if self.stuck.jobs.is_empty()
            && let Some(open) = self.open.upgrade()
        {
            open.store
                .diagnostics()
                .passed(&codes::CORE_UPKEEP_FAILED, Op::of("image.rescue"));
        }
    }

    /// The jobs whose pictures are to be brought in, those that ComfyUI need not be asked about
    /// first; `None` when there is nothing more to do: the workspace closed, or ComfyUI's folder
    /// can't be read, which is told.
    async fn jobs(&mut self) -> Option<Vec<DeadJob>> {
        let root = self.root.clone();
        let found = blocking(move || salvage::jobs_with_outputs(&root)).await;
        let open = self.open.upgrade()?;
        let found = match found {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                tracing::warn!(error = %e, "ComfyUI's output folder can't be read");
                let diagnostics = open.store.diagnostics();
                diagnostics.report(
                    &codes::CORE_UPKEEP_FAILED,
                    Op::of("image.rescue"),
                    &format!(
                        "ComfyUI's output folder can't be read, so pictures that stopped jobs may \
                         have left there weren't brought in. The next start tries again: {e}"
                    ),
                    json!({"jobs": [], "code": code_of(&e)}),
                );
                return None;
            }
            // ComfyUI makes its folder with its first output.
            found => found.unwrap_or_default(),
        };
        let mut jobs = Vec::new();
        for (id, pictures) in found {
            match record::get(&open.state, id.as_str()).await {
                Ok(Some(row))
                    if is_picture_job(&row.kind)
                        && row.status.is_final()
                        && row.status != JobStatus::Succeeded =>
                {
                    jobs.push(DeadJob::new(id, row));
                }
                // Not this workspace's, or nothing of its is left over.
                Ok(_) => {}
                Err(e) => {
                    let why = format!("the list of its jobs can't be read ({})", e.kind());
                    let code = codes::STATE_UNAVAILABLE.code.to_string();
                    self.stuck.add(&id, pictures, code, why);
                }
            }
        }
        jobs.sort_by_key(|job| job.prompt.is_some());
        Some(jobs)
    }

    /// Whether ComfyUI writes no more pictures of `job`: it is done with its prompt or doesn't know
    /// it, or nobody listens there. Not while it can't tell.
    async fn is_over(&self, job: &DeadJob) -> bool {
        let Some(engines) = self.engines.upgrade() else {
            return false;
        };
        let (Some(prompt), Some(client)) = (&job.prompt, engines.comfy().client()) else {
            return !self.stop.is_cancelled();
        };
        tokio::select! {
            biased;
            () = self.stop.cancelled() => false,
            state = client.state(prompt) => match state {
                Ok(RemoteState::Done(_) | RemoteState::Cancelled | RemoteState::Gone)
                | Err(ComfyError::Refused(_)) => true,
                Ok(RemoteState::Queued | RemoteState::Running) | Err(_) => false,
            },
        }
    }

    /// Brings the pictures of `job` into a staging folder of their own. False when somebody still
    /// writes to one, which is to be looked at again.
    async fn bring_in(&mut self, store: &Arc<Store>, job: &DeadJob) -> bool {
        self.stuck.jobs.remove(&job.id);
        let known = Known::of(store, job).await;
        let (root, prefix) = (self.root.clone(), job_prefix(&job.id));
        let looked = blocking(move || {
            let mut left = Vec::new();
            let mut names = salvage::outputs_of(&root, &prefix)?;
            names.retain(|name| known.is_new(&root, name, &mut left));
            Ok((names, left))
        });
        let (names, mut left) = match looked.await {
            Ok(looked) => looked,
            Err(e) => (Vec::new(), vec![Stays::Failed(e)]),
        };
        if !names.is_empty() {
            match Staging::in_workspace(store).await {
                Ok(staging) => {
                    let points = store.failpoints();
                    let done = salvage::salvage_files(&self.root, names, &staging, points).await;
                    staging.let_go(store).await;
                    left.extend(done.left);
                }
                Err(e) => {
                    let why = e.to_error("").message;
                    self.stuck.add(&job.id, names.len(), e.code(), why);
                }
            }
        }
        let mut over = true;
        for stays in left {
            match stays {
                Stays::Written => over = false,
                Stays::Failed(e) => self.stuck.add(&job.id, 1, code_of(&e), e.to_string()),
            }
        }
        over
    }
}

/// What the workspace has of a job's pictures already.
struct Known {
    /// The SHA-256 of every file in a run of the job's asset.
    in_runs: HashSet<String>,
    /// The workspace's staging folder.
    staging: PathBuf,
}

impl Known {
    async fn of(store: &Store, job: &DeadJob) -> Known {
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
    fn is_new(&self, root: &Path, name: &str, left: &mut Vec<Stays>) -> bool {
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

/// The pictures that stay in ComfyUI's folder until the next start.
#[derive(Default)]
struct Stuck {
    /// The jobs, each with how many of its pictures.
    jobs: BTreeMap<JobId, usize>,
    /// The code and the words of the last reason.
    code: String,
    why: String,
}

impl Stuck {
    fn add(&mut self, job: &JobId, pictures: usize, code: String, why: String) {
        *self.jobs.entry(job.clone()).or_default() += pictures;
        (self.code, self.why) = (code, why);
    }

    fn tell(&self, store: &Store) {
        let pictures: usize = self.jobs.values().sum();
        tracing::info!(pictures, code = %self.code, "pictures of an earlier core run stay in ComfyUI's folder");
        let jobs: Vec<&str> = self.jobs.keys().map(JobId::as_str).collect();
        store.diagnostics().report(
            &codes::CORE_UPKEEP_FAILED,
            Op::of("image.rescue"),
            &format!(
                "Of the pictures that stopped jobs left in ComfyUI's output folder, {} couldn't be \
                 brought into the workspace. They stay there, and the next start tries again: {}",
                counted(pictures, "picture", "pictures"),
                self.why
            ),
            json!({"jobs": jobs, "code": self.code}),
        );
    }
}

/// The store's code for a failed file call.
fn code_of(e: &io::Error) -> String {
    StoreError::io(&WsPath::from_disk(String::new()), e).code()
}

/// Runs a blocking file call on the blocking pool.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let done = tokio::task::spawn_blocking(f).await;
    done.unwrap_or_else(|e| Err(io::Error::other(e)))
}
