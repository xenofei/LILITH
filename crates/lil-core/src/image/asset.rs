//! The asset that a round of pictures goes into.

use lil_protocol::{ErrorBody, codes};
use lil_schema::{Manifest, Status};

use super::IMAGE_ASSET;
use crate::pipeline::candidate::damaged;
use crate::store::StoreError;
use crate::tools::CallCtx;
use crate::tools::asset_tools::{Asset, asset_of, invalid, read_manifest, unknown_asset};

/// The asset `asset_id`, for a new round, and its manifest. `or` is what a refusal says can be done
/// instead, as an order: "pick another one".
///
/// # Errors
/// [`asset_of`]'s; `asset.unknown`; `manifest.needs_repair`; `params.invalid` for an asset of
/// another type; `status.invalid_transition` for one that takes no new run.
pub(super) async fn existing(
    ctx: &CallCtx,
    project: Option<String>,
    asset_id: &str,
    or: &str,
) -> Result<(Asset, Manifest), ErrorBody> {
    let asset = asset_of(ctx, project, asset_id).await?;
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    let manifest = read_manifest(asset.store(), &asset.manifest)
        .await
        .map_err(error)?;
    let Some(manifest) = manifest else {
        return Err(unknown_asset(ctx, &asset));
    };
    if damaged(&manifest) {
        return Err(error(StoreError::NeedsRepair(asset.manifest.clone())));
    }
    let view = manifest.view();
    let kind = view.asset_type.unwrap_or_default();
    if kind != IMAGE_ASSET {
        return Err(invalid(
            ctx,
            format!(
                "The asset `{asset_id}` is of the type `{}`, and pictures go into one of the type \
                 `{IMAGE_ASSET}`, so {or}.",
                lil_parse::shown_text(&kind, 80)
            ),
        ));
    }
    let undo = match view.status {
        Some(Status::Blocked) => "Unblock it",
        Some(Status::Deprecated) => "Bring it back",
        _ => return Ok((asset, manifest)),
    };
    let status = view.status.map_or("", Status::as_str);
    Err(ErrorBody::new(
        &codes::STATUS_INVALID_TRANSITION,
        format!(
            "The asset `{asset_id}` is {status}, so it takes no new pictures. {undo} first, or {or}."
        ),
        ctx.trace_id.clone(),
    ))
}
