//! What the asset tools share: the asset a call works on, its manifest, and the errors that name
//! it.

use std::sync::Arc;

use lil_protocol::ErrorBody;
use lil_protocol::codes::{ASSET_UNKNOWN, PARAMS_INVALID};
use lil_schema::{Manifest, is_asset_id, is_slug};
use serde_json::{Value, json};

use crate::pipeline::asset_topic;
use crate::projects::{ProjectFile, read_project, unknown_project};
use crate::store::{Store, StoreError, WsPath};
use crate::tools::registry::CallCtx;
use crate::workspace::OpenWorkspace;

/// The asset a call works on.
pub(crate) struct Asset {
    pub(super) open: Arc<OpenWorkspace>,
    pub(crate) project: String,
    pub(crate) asset_id: String,
    /// `projects/<project>/assets/<asset_id>`.
    pub(super) dir: WsPath,
    /// `<dir>/<asset_id>.manifest.json`.
    pub(crate) manifest: WsPath,
}

impl Asset {
    pub(crate) fn store(&self) -> &Arc<Store> {
        &self.open.store
    }

    pub(crate) fn topic(&self) -> String {
        asset_topic(&self.open.ws.id, &self.project, &self.asset_id)
    }
}

pub(crate) fn invalid(ctx: &CallCtx, why: String) -> ErrorBody {
    ErrorBody::new(&PARAMS_INVALID, why, ctx.trace_id.clone())
}

pub(super) fn traced(ctx: &CallCtx, mut e: ErrorBody) -> ErrorBody {
    e.trace_id.clone_from(&ctx.trace_id);
    e
}

/// An error's `data` that names the asset ([`ErrorBody::about`]).
pub(super) fn named(project: &str, asset_id: &str) -> Value {
    json!({ "project": project, "asset_id": asset_id })
}

pub(super) const NOT_A_SLUG: &str = "That is not a project slug";
pub(super) const NOT_AN_ASSET_ID: &str = "That is not an asset id: a lowercase letter, then lowercase \
                               letters, digits and '_', at most 63 characters";

pub(crate) fn unknown_asset(ctx: &CallCtx, a: &Asset) -> ErrorBody {
    ErrorBody::new(
        &ASSET_UNKNOWN,
        "There is no such asset in this project; assets.query lists the assets there are.",
        ctx.trace_id.clone(),
    )
    .about(named(&a.project, &a.asset_id))
}

/// The call's asset: names checked, the project must exist, and no folder on the way to the
/// asset may be a link.
/// `params.invalid` unless `project` is a project slug and `asset_id` an asset id.
pub(crate) fn validate_ids(ctx: &CallCtx, project: &str, asset_id: &str) -> Result<(), ErrorBody> {
    if !is_slug(project) {
        return Err(invalid(ctx, NOT_A_SLUG.to_string()).about(json!({ "project": project })));
    }
    if !is_asset_id(asset_id) {
        return Err(invalid(ctx, NOT_AN_ASSET_ID.to_string()).about(named(project, asset_id)));
    }
    Ok(())
}

pub(crate) async fn asset_of(
    ctx: &CallCtx,
    project: Option<String>,
    asset_id: &str,
) -> Result<Asset, ErrorBody> {
    let open = ctx.workspace()?.clone();
    let project = project.unwrap_or_else(|| ctx.project_or_default());
    validate_ids(ctx, &project, asset_id)?;
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    if read_project(&open.store, &project).await.map_err(error)? == ProjectFile::Missing {
        return Err(traced(ctx, unknown_project(&project)));
    }
    let dir = WsPath::parse(&format!("projects/{project}/assets/{asset_id}")).map_err(error)?;
    let manifest = dir
        .join(&format!("{asset_id}.manifest.json"))
        .map_err(error)?;
    open.store.refuse_links(&dir).await.map_err(error)?;
    Ok(Asset {
        open,
        project,
        asset_id: asset_id.to_string(),
        dir,
        manifest,
    })
}

/// The manifest at `rel`, parsed; `None` when there is none. One that doesn't parse is
/// `manifest.needs_repair`.
pub(crate) async fn read_manifest(
    store: &Store,
    rel: &WsPath,
) -> Result<Option<Manifest>, StoreError> {
    let Some(bytes) = store.read(rel).await? else {
        return Ok(None);
    };
    std::str::from_utf8(&bytes)
        .ok()
        .and_then(|t| Manifest::parse(t).ok())
        .map(|(m, _)| Some(m))
        .ok_or_else(|| StoreError::NeedsRepair(rel.clone()))
}

pub(super) fn conflict(rel: &WsPath) -> StoreError {
    StoreError::HashConflict {
        path: rel.clone(),
        backup: None,
        cloud_only: false,
        kept: Vec::new(),
    }
}
