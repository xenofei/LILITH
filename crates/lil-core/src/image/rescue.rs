//! The pictures that a core which died, or was stopped, left in ComfyUI's output folder (IMG-142,
//! CORE-128): they are brought into the workspace's staging folder, where they are orphans that
//! their owner puts to use or throws away.
//!
//! [`start`] looks when a workspace's jobs were recovered, for the picture jobs of that workspace
//! that ended without a run and have files there ([`salvage::jobs_with_outputs`]) or a prompt that
//! ComfyUI still holds; a job that worked, one that hasn't ended and everybody else's files are left
//! alone. A picture comes in once ComfyUI no longer holds its job's prompt: each look asks it once
//! for its queue, and then lists the files, so those of a prompt that ends in between are seen. It
//! looks again every [`LOOK_EVERY`] until nothing is left to wait for, and doesn't ask at all when
//! there is no such job. No engine is started for that, and nobody waits for it.
//!
//! No picture comes in twice: one whose copy a dead core had finished is only removed from
//! ComfyUI's folder ([`Known`]). What can't be brought in stays there, is told as the workspace's
//! `core.upkeep_failed`, and is tried again at the next start.

use std::collections::HashSet;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::Duration;

use lil_protocol::codes;
use serde_json::json;
use tokio_util::sync::CancellationToken;

mod known;
mod stuck;

use self::known::Known;
use self::stuck::{Stuck, code_of};
use super::PICTURE_JOBS;
use crate::engines::Engines;
use crate::engines::comfyui::client::ComfyError;
use crate::engines::comfyui::handler::job_prefix;
use crate::engines::comfyui::salvage::{self, Staging, Stays};
use crate::events::Op;
use crate::jobs::record::{self, JobRow};
use crate::jobs::{JobFilter, JobId, JobStatus, StatusSel};
use crate::store::{Store, WsPath};
use crate::workspace::OpenWorkspace;

/// How often ComfyUI is asked for the prompts it holds.
const LOOK_EVERY: Duration = Duration::from_secs(5);

/// How many of the newest ended picture jobs of each kind are looked at for a prompt that ComfyUI
/// still holds. The suite sends one prompt at a time, so an older one's is long over.
const NEWEST_ENDED: u32 = 100;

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
    fn new(row: JobRow) -> DeadJob {
        let manifest = row.project.zip(row.asset_id).and_then(|(project, asset)| {
            WsPath::parse(&format!(
                "projects/{project}/assets/{asset}/{asset}.manifest.json"
            ))
            .ok()
        });
        DeadJob {
            id: JobId(row.job_id),
            prompt: row.external_id.or(row.withdrawn_id),
            manifest,
        }
    }

    /// Whether ComfyUI, which holds the prompts `held`, may still draw for it.
    fn is_held(&self, held: &HashSet<String>) -> bool {
        self.prompt.as_ref().is_some_and(|p| held.contains(p))
    }
}

/// Whether the job of `row` is a picture job that ended without a run.
fn is_dead(row: &JobRow) -> bool {
    PICTURE_JOBS.contains(&row.kind.as_str())
        && row.status.is_final()
        && row.status != JobStatus::Succeeded
}

impl Rescue {
    async fn run(mut self) {
        let mut ended = self.ended().await;
        let Some(left) = self.jobs(Vec::new(), &HashSet::new()).await else {
            return;
        };
        let mut told = Stuck::default();
        if ended.is_empty() && left.is_empty() {
            self.finish(&mut told);
            return;
        }
        // The jobs that wait, once ComfyUI has answered.
        let mut waiting: Option<Vec<DeadJob>> = None;
        let mut waits = false;
        loop {
            if let Some(held) = self.held().await {
                let jobs = match waiting.take() {
                    Some(jobs) => jobs,
                    None => match self.jobs(std::mem::take(&mut ended), &held).await {
                        Some(jobs) => jobs,
                        None => return,
                    },
                };
                let mut later = Vec::new();
                for job in jobs {
                    if self.stop.is_cancelled() {
                        return;
                    }
                    let Some(open) = self.open.upgrade() else {
                        return;
                    };
                    if job.is_held(&held) || !self.bring_in(&open.store, &job).await {
                        later.push(job);
                    }
                }
                if later.is_empty() {
                    break;
                }
                waiting = Some(later);
            }
            self.tell(&mut told);
            if !waits {
                waits = true;
                tracing::info!(
                    "ComfyUI may still draw for jobs of an earlier core run; their pictures are brought in once it is done"
                );
            }
            tokio::select! {
                () = self.stop.cancelled() => return,
                () = tokio::time::sleep(LOOK_EVERY) => {}
            }
            if self.open.strong_count() == 0 {
                return;
            }
        }
        self.finish(&mut told);
    }

    /// Tells what stays in ComfyUI's folder, unless that is what was `told` last.
    fn tell(&self, told: &mut Stuck) {
        if !self.stuck.is_empty()
            && self.stuck != *told
            && let Some(open) = self.open.upgrade()
        {
            self.stuck.tell(&open.store);
            *told = self.stuck.clone();
        }
    }

    /// The last word: what stays, or that nothing does.
    fn finish(&self, told: &mut Stuck) {
        self.tell(told);
        if self.stuck.is_empty()
            && let Some(open) = self.open.upgrade()
        {
            open.store
                .diagnostics()
                .passed(&codes::CORE_UPKEEP_FAILED, Op::of("image.rescue"));
        }
    }

    /// The prompts that ComfyUI holds, running or waiting; none when nobody listens there. `None`
    /// when it can't tell.
    async fn held(&self) -> Option<HashSet<String>> {
        let engines = self.engines.upgrade()?;
        let Some(client) = engines.comfy().client() else {
            return Some(HashSet::new());
        };
        let queue = tokio::select! {
            biased;
            () = self.stop.cancelled() => return None,
            queue = client.queue() => queue,
        };
        match queue {
            Ok(queue) => {
                let entries = queue.running.into_iter().chain(queue.pending);
                Some(entries.map(|e| e.prompt_id).collect())
            }
            Err(ComfyError::Refused(_)) => Some(HashSet::new()),
            Err(_) => None,
        }
    }

    /// The newest dead jobs that sent ComfyUI a prompt.
    async fn ended(&mut self) -> Vec<DeadJob> {
        let Some(open) = self.open.upgrade() else {
            return Vec::new();
        };
        let mut jobs = Vec::new();
        for kind in PICTURE_JOBS {
            let ended = JobFilter {
                status: Some(StatusSel::Many(
                    [JobStatus::Failed, JobStatus::Cancelled]
                        .map(|s| s.wire().to_string())
                        .to_vec(),
                )),
                kind: Some(kind.to_string()),
                ..JobFilter::default()
            };
            match record::list_brief(&open.state, &ended, None, NEWEST_ENDED, None).await {
                Ok(rows) => {
                    let dead = rows.into_iter().filter(is_dead).map(DeadJob::new);
                    jobs.extend(dead.filter(|job| job.prompt.is_some()));
                }
                Err(e) => {
                    self.stuck.unlisted = true;
                    self.stuck.unread(&e);
                }
            }
        }
        jobs
    }

    /// The jobs whose pictures are to be brought in: every dead one with files in ComfyUI's folder,
    /// and those of `ended` whose prompt is among the `held`. `None` when there is nothing more to
    /// do: the workspace closed, or ComfyUI's folder can't be read, which is told.
    async fn jobs(&mut self, ended: Vec<DeadJob>, held: &HashSet<String>) -> Option<Vec<DeadJob>> {
        let root = self.root.clone();
        let found = blocking(move || salvage::jobs_with_outputs(&root)).await;
        let open = self.open.upgrade()?;
        let mut found = match found {
            Ok(found) => found,
            Err(e) => {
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
        };
        let mut jobs = Vec::new();
        for job in ended {
            let has_files = found.remove(&job.id).is_some();
            if has_files || job.is_held(held) {
                jobs.push(job);
            }
        }
        self.stuck.jobs.clear();
        for (id, pictures) in found {
            match record::get(&open.state, id.as_str()).await {
                Ok(Some(row)) if is_dead(&row) => jobs.push(DeadJob::new(row)),
                // Not this workspace's, or nothing of its is left over.
                Ok(_) => {}
                Err(e) => {
                    self.stuck.jobs.insert(id, pictures);
                    self.stuck.unread(&e);
                }
            }
        }
        Some(jobs)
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

/// Runs a blocking file call on the blocking pool.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let done = tokio::task::spawn_blocking(f).await;
    done.unwrap_or_else(|e| Err(io::Error::other(e)))
}
