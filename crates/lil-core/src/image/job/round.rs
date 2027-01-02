//! The candidate run a picture job records (CORE-023, PFP-R4): which picture is which take, the
//! run's files and recipe, and the checks of the project and the asset, which may have changed
//! while ComfyUI drew.
//!
//! Whatever fails here ends the job for good, and nothing is deleted: the pictures stay where they
//! are, listed as orphans, and the error says in which folder.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use lil_protocol::{ErrorBody, codes};
use lil_schema::attribution::ActorKind;
use lil_schema::{Actor, Manifest, StatusBy};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{bug, traced};
use crate::engines::Engines;
use crate::engines::comfyui::environment::record_part;
use crate::engines::comfyui::handler::StagedOutput;
use crate::image::IMAGE_ASSET;
use crate::image::adapters::picture_of;
use crate::jobs::JobCtx;
use crate::pipeline::candidate::read_manifest;
use crate::pipeline::{NewRun, RecordPlan, StagedFile, actor_of, open_run, plan_run, status_by};
use crate::projects::{ProjectFile, read_project, unknown_project};
use crate::store::{STAGING_DIR, StagingHandle, Store, StoreError, WsPath};
use crate::tools::CallCtx;
use crate::workspace::OpenWorkspace;

/// Who asked, as a manifest has them: a job's record is written for its caller.
#[derive(Serialize, Deserialize)]
pub(in crate::image) struct Asker {
    /// `StatusBy`.
    by: String,
    /// `Actor`.
    actor: Value,
}

impl Asker {
    pub(in crate::image) fn of(ctx: &CallCtx) -> Asker {
        let caller = &ctx.session.caller;
        Asker {
            by: status_by(caller).as_str().to_string(),
            actor: actor_of(caller).to_value(),
        }
    }
}

/// What a job's pictures are recorded with.
pub(in crate::image) struct Drawn<'a> {
    /// One for each picture, in the order of the graph's branches.
    pub(in crate::image) seeds: &'a [u64],
    /// The asset is this job's own and has no folder yet.
    pub(in crate::image) new_asset: bool,
    pub(in crate::image) asker: &'a Asker,
    /// The picture they were made from, as a path in the asset; `None` when from nothing. They take
    /// over its trust record (`pipeline::record::inherit_from`).
    pub(in crate::image) made_from: Option<&'a str>,
    /// The run's recipe, of the seed of its first picture and the engine's environment.
    pub(in crate::image) recipe: RecipeOf<'a>,
}

type RecipeOf<'a> = &'a (dyn Fn(u64, Option<Value>) -> Result<Value, ErrorBody> + Send + Sync);

/// A run ready to be recorded.
pub(super) struct Round {
    pub(super) run_id: String,
    /// The first take's candidate ref.
    pub(super) first_ref: String,
    /// Each take's path in the workspace.
    pub(super) paths: Vec<String>,
    pub(super) plan: RecordPlan,
    /// Where the pictures may be when the plan can't be applied: the run's folder, where the
    /// Record step moves them first, and the staging folder.
    pub(super) folders: Vec<WsPath>,
}

/// The run of `staged`, the pictures the job's prompt made. Its plan holds the asset's version
/// lock until it is applied.
///
/// # Errors
/// `core.bug` for an output that is no picture of the request; `project.unknown` or
/// `asset.unknown` when it went while the pictures were drawn; the store's errors.
pub(super) async fn round(
    job: &JobCtx,
    engines: &Engines,
    drawn: Drawn<'_>,
    staged: Vec<StagedOutput>,
) -> Result<Round, ErrorBody> {
    let Some(open) = &job.workspace else {
        return Err(bug("A picture job has no workspace.", job));
    };
    let handle = staged.first().and_then(|f| handle_of(&f.path));
    let in_staging = handle.as_ref().map(folder_of);
    match plan(job, open, engines, drawn, staged).await {
        Ok(mut round) => {
            round.folders.extend(in_staging);
            Ok(round)
        }
        Err(error) => Err(match handle {
            Some(handle) => kept_in(&open.store, handle, error).await,
            None => error,
        }),
    }
}

async fn plan(
    job: &JobCtx,
    open: &OpenWorkspace,
    engines: &Engines,
    drawn: Drawn<'_>,
    staged: Vec<StagedOutput>,
) -> Result<Round, ErrorBody> {
    let store = &open.store;
    let failed = |e: StoreError| e.to_error(&job.trace_id);
    let (Some(project), Some(asset_id)) = (job.spec.project.clone(), job.spec.asset_id.clone())
    else {
        return Err(bug("A picture job names no asset.", job));
    };
    let pictures = by_branch(staged, drawn.seeds.len()).map_err(|why| bug(&why, job))?;
    if read_project(store, &project).await.map_err(failed)? == ProjectFile::Missing {
        return Err(traced(job, unknown_project(&project)));
    }
    let dir = WsPath::parse(&format!("projects/{project}/assets/{asset_id}")).map_err(failed)?;
    store.refuse_links(&dir).await.map_err(failed)?;
    let environment = record_part(engines, None).await.capture;

    let opened = open_run(store, &project, &asset_id).await.map_err(failed)?;
    let manifest = dir
        .join(&format!("{asset_id}.manifest.json"))
        .map_err(failed)?;
    // Under the version lock, which a trash takes too.
    if !drawn.new_asset
        && read_manifest(store, &manifest)
            .await
            .map_err(failed)?
            .is_none()
    {
        return Err(ErrorBody::new(
            &codes::ASSET_UNKNOWN,
            format!("The asset `{asset_id}` was removed while its pictures were drawn."),
            job.trace_id.clone(),
        ));
    }
    let run_id = opened.run_id().to_string();
    let seed_of = |branch: u32| drawn.seeds[branch as usize - 1];
    let first = pictures.keys().next().copied().unwrap_or(1);
    let recipe = (drawn.recipe)(seed_of(first), environment).map_err(|e| traced(job, e))?;
    let made = pictures.len();
    let staged: Vec<StagedFile> = (1_u32..)
        .zip(pictures)
        .map(|(take, (branch, output))| {
            let mut entry = Map::from_iter([
                ("seed".to_string(), json!(seed_of(branch))),
                ("take".to_string(), json!(take)),
                ("primary".to_string(), json!(true)),
            ]);
            if let Some(from) = drawn.made_from {
                entry.insert("role".to_string(), json!("derived"));
                entry.insert("from".to_string(), json!(from));
            }
            StagedFile {
                from: output.path,
                name: format!("{run_id}_{take}.png"),
                sha256: output.sha256,
                entry,
                // The suite made it: nothing of its own to be trusted or not.
                trust: None,
            }
        })
        .collect();
    let folder = dir.join(&format!("candidates/{run_id}")).map_err(failed)?;
    let paths = staged
        .iter()
        .map(|f| format!("{folder}/{}", f.name))
        .collect();
    let run = NewRun {
        project,
        asset_id: asset_id.clone(),
        asset_type: IMAGE_ASSET.to_string(),
        files: staged,
        recipe: Some(recipe),
        also: None,
        by: StatusBy::from_wire(&drawn.asker.by),
        actor: actor(&drawn.asker.actor),
        who: job.writer,
        progress: format!("made {made} picture(s) in {asset_id} as candidate run {run_id}"),
    };
    let (mut plan, refs) = plan_run(&open.ws.id, opened, run).map_err(failed)?;
    say_why(&mut plan, asset_id);
    Ok(Round {
        run_id,
        first_ref: refs.into_iter().next().unwrap_or_default(),
        paths,
        plan,
        folders: vec![folder],
    })
}

/// The outputs by the branch of the graph that made them. ComfyUI promises no order, so only an
/// output's node says whose it is.
fn by_branch(
    staged: Vec<StagedOutput>,
    requested: usize,
) -> Result<BTreeMap<u32, StagedOutput>, String> {
    let mut pictures = BTreeMap::new();
    for output in staged {
        let node = output.node.clone();
        let branch = picture_of(&node)
            .filter(|branch| *branch as usize <= requested)
            .ok_or_else(|| {
                format!("ComfyUI gave a file of node {node}, which draws no picture.")
            })?;
        if pictures.insert(branch, output).is_some() {
            return Err(format!("ComfyUI gave two files for picture {branch}."));
        }
    }
    if pictures.is_empty() {
        return Err("ComfyUI said it was done and gave no picture.".to_string());
    }
    Ok(pictures)
}

/// The actor the call left in the job's arguments ([`Actor::to_value`]).
fn actor(value: &Value) -> Actor {
    let text = |key: &str| value[key].as_str().map(String::from);
    Actor {
        kind: ActorKind::from_wire(&text("kind").unwrap_or_default()),
        task_id: text("task_id"),
        conversation_id: text("conversation_id"),
        session_id: text("session_id"),
    }
}

/// Makes the refusal of an asset that takes no new run (blocked or deprecated meanwhile) say so in
/// plain words. Where the pictures are, the Record step's error says itself ([`JobDone::folders`]).
///
/// [`JobDone::folders`]: crate::jobs::JobDone::folders
fn say_why(plan: &mut RecordPlan, asset_id: String) {
    let Some((_, edit)) = plan.commit.manifest.as_mut() else {
        return;
    };
    let inner = edit.clone();
    *edit = Arc::new(move |m: &mut Manifest| {
        let status = m.view().status;
        inner(m).map_err(|e| match (e, status) {
            (StoreError::InvalidTransition(_), Some(status)) => {
                StoreError::InvalidTransition(format!(
                    "The asset `{asset_id}` is {status} now, so the new pictures were not added \
                     to it."
                ))
            }
            (e, _) => e,
        })
    });
}

/// The staging handle that holds `file`.
fn handle_of(file: &Path) -> Option<StagingHandle> {
    let dir = file.parent()?.to_path_buf();
    let id = dir.file_name()?.to_string_lossy().into_owned();
    Some(StagingHandle { id, dir })
}

fn folder_of(handle: &StagingHandle) -> WsPath {
    WsPath::from_disk(format!("{STAGING_DIR}/{}", handle.id))
}

/// `error`, saying that the pictures stay in the staging folder of `handle`. The handle is given
/// back, so the folder is listed among the orphans from now on.
async fn kept_in(store: &Arc<Store>, handle: StagingHandle, mut error: ErrorBody) -> ErrorBody {
    // A line of its own, its path last (Appendix M "App reports").
    error.message = format!(
        "{}\nThe pictures were made, and are kept in this folder: `{}`",
        error.message,
        folder_of(&handle).as_str()
    );
    store.let_go(handle).await;
    error
}
