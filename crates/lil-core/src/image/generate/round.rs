//! The candidate run a picture job records (CORE-023, PFP-R4): which picture is which take, the
//! run's files and recipe, and the checks of the project and the asset, which may have changed
//! while ComfyUI drew.
//!
//! Whatever fails here ends the job for good, and nothing is deleted: the pictures stay where they
//! are, listed as orphans, and the error says in which folder.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use lil_protocol::{ErrorBody, codes};
use lil_schema::attribution::ActorKind;
use lil_schema::model_profile::ModelProfile;
use lil_schema::{Actor, Manifest, StatusBy};
use serde_json::{Map, Value, json};

use super::args::PictureArgs;
use crate::engines::Engines;
use crate::engines::comfyui::environment::record_part;
use crate::engines::comfyui::handler::StagedOutput;
use crate::image::adapters::picture_of;
use crate::image::recipe::{UsedProfile, draft_recipe};
use crate::image::{IMAGE_ASSET, Installed};
use crate::jobs::JobCtx;
use crate::pipeline::candidate::read_manifest;
use crate::pipeline::{NewRun, RecordPlan, StagedFile, open_run, plan_run};
use crate::projects::{ProjectFile, read_project, unknown_project};
use crate::store::{STAGING_DIR, StagingHandle, Store, StoreError, WsPath};
use crate::workspace::OpenWorkspace;

/// What the pictures were drawn with.
pub(super) struct Drawn<'a> {
    pub(super) request: &'a PictureArgs,
    pub(super) profile: &'a ModelProfile,
    pub(super) files: &'a Installed,
}

/// A run ready to be recorded.
pub(super) struct Round {
    pub(super) run_id: String,
    /// The first take's candidate ref.
    pub(super) first_ref: String,
    /// Each take's path in the workspace.
    pub(super) paths: Vec<String>,
    pub(super) plan: RecordPlan,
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
    let folder = staged.first().and_then(|f| f.path.parent());
    let folder = folder.map(Path::to_path_buf);
    match plan(job, open, engines, drawn, staged).await {
        Ok(round) => Ok(round),
        Err(error) => Err(match folder {
            Some(folder) => kept_in(&open.store, folder, error).await,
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
    let Drawn {
        request,
        profile,
        files,
    } = drawn;
    let store = &open.store;
    let failed = |e: StoreError| e.to_error(&job.trace_id);
    let (Some(project), Some(asset_id)) = (job.spec.project.clone(), job.spec.asset_id.clone())
    else {
        return Err(bug("A picture job names no asset.", job));
    };
    let pictures = by_branch(staged, request.seeds.len()).map_err(|why| bug(&why, job))?;
    if read_project(store, &project).await.map_err(failed)? == ProjectFile::Missing {
        let mut error = unknown_project(&project);
        error.trace_id.clone_from(&job.trace_id);
        return Err(error);
    }
    let dir = WsPath::parse(&format!("projects/{project}/assets/{asset_id}")).map_err(failed)?;
    store.refuse_links(&dir).await.map_err(failed)?;
    let environment = record_part(engines, None).await.capture;

    let opened = open_run(store, &project, &asset_id).await.map_err(failed)?;
    let manifest = dir
        .join(&format!("{asset_id}.manifest.json"))
        .map_err(failed)?;
    // Under the version lock, which a trash takes too.
    if !request.new_asset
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
    let seed_of = |branch: u32| request.seeds[branch as usize - 1];
    let first = pictures.keys().next().copied().unwrap_or(1);
    let used = UsedProfile {
        id: &request.profile.id,
        hash: &request.profile.hash,
        profile,
    };
    let recipe = draft_recipe(&used, files, &request.draft(), seed_of(first), environment)
        .map_err(|mut e| {
            e.trace_id.clone_from(&job.trace_id);
            e
        })?;
    let made = pictures.len();
    let staged: Vec<StagedFile> = (1_u32..)
        .zip(pictures)
        .map(|(take, (branch, output))| StagedFile {
            from: output.path,
            name: format!("{run_id}_{take}.png"),
            sha256: output.sha256,
            entry: Map::from_iter([
                ("seed".to_string(), json!(seed_of(branch))),
                ("take".to_string(), json!(take)),
                ("primary".to_string(), json!(true)),
            ]),
            // The suite made it: nothing to be trusted or not.
            trust: None,
        })
        .collect();
    let folder = format!("{dir}/candidates/{run_id}/");
    let paths = staged
        .iter()
        .map(|f| format!("{folder}{}", f.name))
        .collect();
    let run = NewRun {
        project,
        asset_id: asset_id.clone(),
        asset_type: IMAGE_ASSET.to_string(),
        files: staged,
        recipe: Some(recipe),
        also: None,
        by: StatusBy::from_wire(&request.by),
        actor: actor(&request.actor),
        who: job.writer,
        progress: format!("made {made} picture(s) in {asset_id} as candidate run {run_id}"),
    };
    let (mut plan, refs) = plan_run(&open.ws.id, opened, run).map_err(failed)?;
    say_where(&mut plan, asset_id, folder);
    Ok(Round {
        run_id,
        first_ref: refs.into_iter().next().unwrap_or_default(),
        paths,
        plan,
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

/// Makes the refusal of an asset that takes no new run (blocked or deprecated meanwhile) say
/// where the pictures are: the Record step moved them into `folder` before it asked the manifest.
fn say_where(plan: &mut RecordPlan, asset_id: String, folder: String) {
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
                     to it. They were made, and are kept in this folder: `{folder}`"
                ))
            }
            (e, _) => e,
        })
    });
}

/// `error`, saying that the pictures stay in the staging folder `dir`. The handle is given back,
/// so the folder is listed among the orphans from now on.
async fn kept_in(store: &Store, dir: PathBuf, mut error: ErrorBody) -> ErrorBody {
    let id = dir.file_name().map(|n| n.to_string_lossy().into_owned());
    let id = id.unwrap_or_default();
    // A line of its own, its path last (Appendix M "App reports").
    error.message = format!(
        "{}\nThe pictures were made, and are kept in this folder: `{STAGING_DIR}/{id}`",
        error.message
    );
    // An error here is that the folder still holds files, as it should.
    let _ = store.release_handle(StagingHandle { id, dir }).await;
    error
}

fn bug(what: &str, job: &JobCtx) -> ErrorBody {
    ErrorBody::new(
        &codes::CORE_BUG,
        format!("{what} This is a bug in LILITH."),
        job.trace_id.clone(),
    )
}
