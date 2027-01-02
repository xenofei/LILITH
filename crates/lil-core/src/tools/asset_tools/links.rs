//! Refs and links: `asset.accept_move` and `asset.make_independent`, which repair a folder moved or
//! copied outside the suite, and `asset.pin_input`.

use lil_protocol::ErrorBody;
use lil_protocol::codes::REF_INVALID;
use lil_schema::{AssetRef, LinkRef, Manifest, YamlEdit};
use serde_json::json;

use super::args::{
    AcceptMoveResult, AssetArgs, MakeIndependentResult, PinArgs, PinResult, RedirectNames,
};
use super::import::takeover_warnings;
use super::shared::{Asset, asset_of, read_manifest, traced, unknown_asset};
use crate::pipeline::{actor_of, asset_topic, signed_off_by, status_by};
use crate::projects::redirects::name_of;
use crate::projects::repair as folder_repair;
use crate::projects::{ProjectFile, Resolver, project_yaml_path, read_project, unknown_project};
use crate::store::{StoreError, Writer};
use crate::tools::registry::CallCtx;

/// The asset folder a repair tool works on: its name checked as a folder's
/// (`folder_repair::check_folder`), then as any call's.
async fn repair_target(ctx: &CallCtx, args: AssetArgs, tool: &str) -> Result<Asset, ErrorBody> {
    let project = args.project.unwrap_or_else(|| ctx.project_or_default());
    let open = ctx.workspace()?.clone();
    folder_repair::check_folder(&open.store, &project, &args.asset_id, tool)
        .await
        .map_err(|e| traced(ctx, e))?;
    asset_of(ctx, Some(project), &args.asset_id).await
}

pub(super) async fn accept_move(
    ctx: &CallCtx,
    args: AssetArgs,
) -> Result<(AcceptMoveResult, String), ErrorBody> {
    let a = repair_target(ctx, args, "asset.accept_move").await?;
    let by = status_by(&ctx.session.caller);
    // The asset's version lock, as `asset.signoff` holds it from its seal to its manifest
    // edit: the repair never lands between the two.
    let guard = a
        .store()
        .version_lock(&a.project, &a.asset_id)
        .lock_owned()
        .await;
    let done = folder_repair::accept_move(
        &a.open.index,
        a.store(),
        &a.project,
        &a.asset_id,
        by.as_str(),
        Some(actor_of(&ctx.session.caller)),
    )
    .await
    .map_err(|e| traced(ctx, e))?;
    drop(guard);
    let warnings = takeover_warnings(&a).await;
    let (from, to) = (name_of(&done.from), name_of(&done.to));
    let event = json!({"kind": "moved", "from": from, "to": to});
    // The old name's topic hears it first, unannounced: a panel following the old name learns
    // where it went, and `workspace` hears of the move once, for the new name (Appendix J).
    ctx.events.publish_unannounced(
        &asset_topic(&a.open.ws.id, &done.from.0, &done.from.1),
        event.clone(),
    );
    ctx.events.publish(&a.topic(), event.clone());
    ctx.events
        .publish(&format!("project:{}", done.to.0), event.clone());
    if done.from.0 != done.to.0 {
        ctx.events
            .publish(&format!("project:{}", done.from.0), event);
    }
    let summary = format!("accepted the move of {from} to {to}");
    Ok((
        AcceptMoveResult {
            project: a.project.clone(),
            asset_id: a.asset_id.clone(),
            redirect: RedirectNames { from, to },
            warnings,
        },
        summary,
    ))
}

pub(super) async fn make_independent(
    ctx: &CallCtx,
    args: AssetArgs,
) -> Result<(MakeIndependentResult, String), ErrorBody> {
    let a = repair_target(ctx, args, "asset.make_independent").await?;
    let guard = a
        .store()
        .version_lock(&a.project, &a.asset_id)
        .lock_owned()
        .await;
    let creation_uuid =
        folder_repair::make_independent(&a.open.index, a.store(), &a.project, &a.asset_id)
            .await
            .map_err(|e| traced(ctx, e))?;
    drop(guard);
    ctx.events.publish(&a.topic(), json!({"kind": "manifest"}));
    let summary = format!("{} has its own creation UUID now", a.asset_id);
    Ok((MakeIndependentResult { creation_uuid }, summary))
}

/// What a pinned ref names from `project`.
enum PinTarget {
    Library(String),
    /// An asset of the workspace, by the name the ref gives: `(project, asset_id)`.
    Asset(String, String),
    /// An asset of another workspace, by its project as written: never followed through this
    /// workspace's redirects.
    Foreign(String),
    /// `style@<n>`: the project's own style bible.
    Style,
}

/// `Err` for text that is neither a link nor a sealed ref. A sealed ref of a workspace other
/// than `ws_id` is [`PinTarget::Foreign`].
fn pin_target(ws_id: &str, project: &str, r: &str) -> Result<PinTarget, ()> {
    if let Ok(link) = r.parse::<LinkRef>() {
        return Ok(match link {
            LinkRef::Local { asset, .. } => PinTarget::Asset(project.to_string(), asset),
            LinkRef::Project { slug, asset, .. } => PinTarget::Asset(slug, asset),
            LinkRef::Library { item, .. } => PinTarget::Library(item),
            LinkRef::Style(_) => PinTarget::Style,
        });
    }
    match r.parse::<AssetRef>() {
        Ok(AssetRef::Sealed {
            ws, project, asset, ..
        }) => Ok(if ws == ws_id {
            PinTarget::Asset(project, asset)
        } else {
            PinTarget::Foreign(project)
        }),
        // A candidate ref is for viewing only, never an input (ARCH-042).
        Ok(AssetRef::Candidate { .. }) | Err(_) => Err(()),
    }
}

/// The `links` source a pinned target needs from `project`: `proj:<slug>` for an asset of
/// another project where it resolves to now (as named when it doesn't resolve, the redirects
/// file doesn't parse, or it is another workspace's), `lib:<item>` for a library item; `None`
/// otherwise.
async fn link_source(resolver: &Resolver<'_>, project: &str, target: PinTarget) -> Option<String> {
    match target {
        PinTarget::Library(item) => Some(format!("lib:{item}")),
        PinTarget::Style => None,
        PinTarget::Foreign(p) => (p != project).then(|| format!("proj:{p}")),
        PinTarget::Asset(p, asset) => {
            let p = match resolver.resolve_name(&p, &asset).await {
                Ok(r) => r.project,
                Err(_) => p,
            };
            (p != project).then(|| format!("proj:{p}"))
        }
    }
}

pub(super) async fn pin_input(
    ctx: &CallCtx,
    args: PinArgs,
) -> Result<(PinResult, String), ErrorBody> {
    let a = asset_of(ctx, args.project, &args.asset_id).await?;
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    let Ok(target) = pin_target(&a.open.ws.id, &a.project, &args.r#ref) else {
        let mut e = ErrorBody::new(
            &REF_INVALID,
            "ref is not a link (<asset_id>@<v>, proj:<slug>/<asset_id>@<v>, lib:<item>@<v>, \
             style@<n>) or a lil:// ref to a sealed version",
            ctx.trace_id.clone(),
        );
        e.data = Some(json!({ "ref": args.r#ref }));
        return Err(e);
    };
    if read_manifest(a.store(), &a.manifest)
        .await
        .map_err(error)?
        .is_none()
    {
        return Err(unknown_asset(ctx, &a));
    }
    let source = {
        let resolver = Resolver::load(&a.open.index, a.store())
            .await
            .map_err(|e| traced(ctx, e))?;
        link_source(&resolver, &a.project, target).await
    };
    // CORE-019: the source goes into the project's `links`, in Execute.
    if let Some(source) = source {
        let yaml = project_yaml_path(&a.project).map_err(|e| traced(ctx, e))?;
        match read_project(a.store(), &a.project).await.map_err(error)? {
            ProjectFile::Missing => return Err(traced(ctx, unknown_project(&a.project))),
            ProjectFile::Unreadable(why) => {
                return Err(error(StoreError::YamlUnsupported(format!(
                    "The project file doesn't parse; fix it first: {yaml}\n{why}"
                ))));
            }
            ProjectFile::Parsed(p) if p.links.contains(&source) => {}
            ProjectFile::Parsed(_) => {
                a.store()
                    .edit_yaml(
                        &yaml,
                        &[YamlEdit::AppendToList {
                            path: vec!["links".to_string()],
                            item: source,
                        }],
                        Writer::of(&ctx.session.caller),
                    )
                    .await
                    .map_err(error)?;
                ctx.events
                    .publish(&format!("project:{}", a.project), json!({"kind": "status"}));
            }
        }
    }
    let entry = json!({
        "ref": args.r#ref,
        "reason": args.reason,
        "by": signed_off_by(&ctx.session.caller),
        "date": lil_schema::time::date(a.store().now_utc()),
    });
    let (rel, r) = (a.manifest.clone(), args.r#ref.clone());
    let edit = move |m: &mut Manifest| {
        if m.get("asset_id").is_none() {
            return Err(StoreError::NeedsRepair(rel.clone()));
        }
        if m.view().pinned_inputs.iter().any(|p| p.r#ref == r) {
            return Ok(());
        }
        m.push("pinned_inputs", entry.clone())
            .map_err(|e| StoreError::manifest_edit(&rel, &e))
    };
    let (after, _) = a
        .store()
        .edit_manifest(&a.manifest, &edit, Writer::of(&ctx.session.caller))
        .await
        .map_err(error)?;
    ctx.events.publish(&a.topic(), json!({"kind": "manifest"}));
    let pinned_inputs = after
        .get("pinned_inputs")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let summary = format!("pinned an input of {}", a.asset_id);
    Ok((PinResult { pinned_inputs }, summary))
}
