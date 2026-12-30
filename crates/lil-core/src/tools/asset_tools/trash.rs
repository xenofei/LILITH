//! `asset.trash` (CORE-157): its facts, its meta and the move ("module docs" below are the
//! parent's).

use std::collections::BTreeSet;

use lil_protocol::ErrorBody;
use lil_protocol::app::{ConfirmFacts, TouchAccess, TrashFacts};
use lil_protocol::codes::{
    ASSET_IN_USE, ASSET_IN_USE_MESSAGE, ASSET_UNKNOWN, PARAMS_INVALID, STATE_UNAVAILABLE,
    WORKSPACE_REQUIRED,
};
use lil_schema::{is_asset_id, is_slug};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};

use super::args::AssetArgs;
use super::shared::{NOT_A_SLUG, NOT_AN_ASSET_ID, asset_of, named, traced};
use crate::projects::Resolver;
use crate::store::ASSET_TRASH_REASON;
use crate::tools::registry::{CallCtx, ConfirmPolicy, ToolMeta, TouchDecl, facts_fn};
use crate::tools::services::{AssetServices, InUse};
use crate::tools::stages::ConfirmInput;
use crate::workspace::OpenWorkspace;

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct TrashResult {
    entry_id: String,
    /// What used the asset when it moved (`<project>/<asset_id>`, sorted).
    dependents: Vec<String>,
}

/// The project and asset id an `asset.trash` call names: `project`, else the call's project
/// (as the confirmation's touch fills `{project}`), both checked as names.
fn trash_names(args: &Value, call_project: Option<&str>) -> Result<(String, String), ErrorBody> {
    let invalid = |why: &str| ErrorBody::new(&PARAMS_INVALID, why, "");
    let project = args
        .get("project")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| call_project.map(str::to_string))
        .unwrap_or_else(|| crate::projects::DEFAULT_PROJECT.to_string());
    let asset_id = args
        .get("asset_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if !is_slug(&project) {
        return Err(invalid(NOT_A_SLUG).about(json!({ "project": project })));
    }
    if !is_asset_id(&asset_id) {
        return Err(invalid(NOT_AN_ASSET_ID).about(named(&project, &asset_id)));
    }
    Ok((project, asset_id))
}

/// Refuses unless `projects/<project>/assets/<asset_id>/` is a live asset folder: the
/// resolver's answer for the name (`asset.unknown`, `asset.trashed`, `ref.redirect_broken`,
/// …), and `asset.unknown` for a name that is no folder but redirects to one (a redirect is
/// never followed).
async fn live_folder(open: &OpenWorkspace, project: &str, asset_id: &str) -> Result<(), ErrorBody> {
    let resolver = Resolver::load(&open.index, &open.store).await?;
    let resolution = resolver.resolve_name(project, asset_id).await?;
    if resolution.redirected_from.is_empty() {
        return Ok(());
    }
    let mut e = ErrorBody::new(
        &ASSET_UNKNOWN,
        format!(
            "There is no such asset folder in this project; the name only \
             redirects to another asset. asset.trash moves an asset's own folder and never \
             follows a redirect; name that asset to trash it. The asset it redirects to: {}/{}",
            resolution.project, resolution.asset_id
        ),
        "",
    );
    e.data = Some(json!({
        "project": project,
        "asset_id": asset_id,
        "redirects_to": format!("{}/{}", resolution.project, resolution.asset_id),
    }));
    Err(e)
}

/// `asset.in_use` naming what uses the asset.
fn in_use_error(by: InUse) -> ErrorBody {
    let by = match by {
        InUse::Job => "job",
        InUse::Signoff => "signoff",
        InUse::Hold => "hold",
    };
    let mut e = ErrorBody::new(&ASSET_IN_USE, ASSET_IN_USE_MESSAGE, "");
    e.data = Some(json!({ "by": by }));
    e
}

/// `state.unavailable` for an empty `asset_use` slot (fail closed).
fn unwired() -> ErrorBody {
    ErrorBody::new(
        &STATE_UNAVAILABLE,
        "Whether this asset is in use can't be told yet (the core is still starting), so it \
         isn't moved to the trash; retry in a moment.",
        "",
    )
}

/// The in-use check through the wired [`crate::tools::AssetUse`] (P4b-R24): an empty slot is
/// `state.unavailable` (fail closed), its error refuses, and a use is `asset.in_use`.
async fn not_in_use(
    services: &AssetServices,
    open: &OpenWorkspace,
    project: &str,
    asset_id: &str,
) -> Result<(), ErrorBody> {
    let Some(asset_use) = services.asset_use.get().cloned() else {
        return Err(unwired());
    };
    match asset_use.in_use(open, project, asset_id).await? {
        None => Ok(()),
        Some(by) => Err(in_use_error(by)),
    }
}

/// The asset's dependents (`asset.get`'s `used_by`: the index's edges to it and to every name
/// that resolves to it), as `<project>/<asset_id>`, deduplicated and sorted. It waits for the
/// index's first run, as every reader of index data does: during a cold rebuild the edges aren't
/// there yet, and "no dependents" would be wrong. An index whose first run failed refuses with its
/// error (`store.io`), never "none".
async fn dependents_of(
    open: &OpenWorkspace,
    project: &str,
    asset_id: &str,
) -> Result<Vec<String>, ErrorBody> {
    open.index
        .ready_result()
        .await
        .map_err(|e| e.to_error(""))?;
    let resolver = Resolver::load(&open.index, &open.store).await?;
    let found: BTreeSet<String> = resolver
        .edges_to(project, asset_id)
        .await?
        .into_iter()
        .map(|e| format!("{}/{}", e.from_project, e.from_asset))
        .collect();
    Ok(found.into_iter().collect())
}

/// `asset.trash`'s facts (Appendix H): every dependent and every sealed version, after the
/// liveness and in-use checks (module docs). Always `Some`.
async fn trash_facts(
    services: &AssetServices,
    i: &ConfirmInput<'_>,
) -> Result<Option<ConfirmFacts>, ErrorBody> {
    let Some(open) = i.workspace else {
        return Err(ErrorBody::new(
            &WORKSPACE_REQUIRED,
            "asset.trash works in a workspace, and the session has none.",
            "",
        ));
    };
    let (project, asset_id) = trash_names(i.args, i.project)?;
    // An unwired slot refuses before anything else is looked at (fail closed).
    if services.asset_use.get().is_none() {
        return Err(unwired());
    }
    live_folder(open, &project, &asset_id).await?;
    not_in_use(services, open, &project, &asset_id).await?;
    let locked = locked_paths(open, &project, &asset_id).await?;
    let dependents = dependents_of(open, &project, &asset_id).await?;
    let versions = open
        .store
        .versions(&project, &asset_id)
        .await
        .map_err(|e| e.to_error(""))?
        .into_iter()
        // A sealed folder the manifest records nowhere is an orphan, not a version.
        .filter(|v| !v.unrecorded)
        .map(|v| v.version.to_string())
        .collect();
    Ok(Some(ConfirmFacts::Trash(TrashFacts {
        dependents_total: u32::try_from(dependents.len()).unwrap_or(u32::MAX),
        dependents,
        versions,
        locked_total: u32::try_from(locked.len()).unwrap_or(u32::MAX),
        locked,
        versions_truncated: false,
    })))
}

/// The paths the asset's manifests `locks`, workspace-relative under the folder as it is now,
/// sorted and deduplicated (owner decision 2026-11-07: the card's warning). Every manifest of
/// the folder counts, found as the index finds them (`Store::asset_locks`), so a folder renamed
/// outside the suite still warns. A manifest that doesn't parse refuses (`manifest.needs_repair`):
/// the facts would be wrong.
async fn locked_paths(
    open: &OpenWorkspace,
    project: &str,
    asset_id: &str,
) -> Result<Vec<String>, ErrorBody> {
    let folder = format!("projects/{project}/assets/{asset_id}");
    let found: BTreeSet<String> = open
        .store
        .asset_locks(&folder, None)
        .await
        .map_err(|e| e.to_error(""))?
        .into_iter()
        .flat_map(|(_, locks)| locks)
        .map(|entry| {
            let entry = entry.replace('\\', "/");
            format!("{folder}/{}", entry.trim_start_matches('/'))
        })
        .collect();
    Ok(found.into_iter().collect())
}

/// `asset.trash`'s core-internal meta (P4b-R9, P4b-R33; Appendix H): it asks every caller, it
/// touches the asset's folder (`delete`), and its facts are [`trash_facts`].
pub(super) fn trash_meta(services: &AssetServices) -> ToolMeta {
    let services = services.clone();
    ToolMeta {
        confirm_policy: ConfirmPolicy::EveryCaller,
        touches: vec![TouchDecl {
            template: "projects/{project}/assets/{asset_id}/",
            access: TouchAccess::Delete,
        }],
        facts: Some(facts_fn(move |i| {
            let services = services.clone();
            Box::pin(async move { trash_facts(&services, i).await })
        })),
        stored: None,
        finished: None,
        replay: None,
    }
}

pub(super) async fn trash(
    ctx: &CallCtx,
    services: &AssetServices,
    args: AssetArgs,
) -> Result<(TrashResult, String), ErrorBody> {
    let a = asset_of(ctx, args.project, &args.asset_id).await?;
    let open = a.open.clone();
    // Checked again at the run: the approved retry's facts check passed moments ago, but the
    // run is what moves (P4b-R24).
    live_folder(&open, &a.project, &a.asset_id)
        .await
        .map_err(|e| traced(ctx, e))?;
    not_in_use(services, &open, &a.project, &a.asset_id)
        .await
        .map_err(|e| traced(ctx, e))?;
    // The version lock without waiting: held means a sign-off (or a repair) is working on the
    // asset now.
    let guard = a
        .store()
        .version_lock(&a.project, &a.asset_id)
        .try_lock_owned()
        .map_err(|_| traced(ctx, in_use_error(InUse::Signoff)))?;
    // The dependents at the move: one added since the facts were checked is reported here.
    let dependents = dependents_of(&open, &a.project, &a.asset_id)
        .await
        .map_err(|e| traced(ctx, e))?;
    let record = a
        .store()
        .trash(&a.dir, ASSET_TRASH_REASON)
        .await
        .map_err(|e| e.to_error(&ctx.trace_id))?;
    drop(guard);
    ctx.events.publish(
        &a.topic(),
        json!({"kind": "trashed", "entry_id": record.entry_id}),
    );
    ctx.events.publish(
        &format!("project:{}", a.project),
        json!({"kind": "trashed", "asset_id": a.asset_id, "entry_id": record.entry_id}),
    );
    let summary = format!(
        "moved {} to the trash (entry {})",
        a.asset_id, record.entry_id
    );
    Ok((
        TrashResult {
            entry_id: record.entry_id,
            dependents,
        },
        summary,
    ))
}
