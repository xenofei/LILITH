//! `asset.request_signoff` and `asset.deprecate`: the tools that only change an asset's status.

use std::sync::Arc;

use lil_protocol::ErrorBody;
use lil_schema::{Manifest, Status, StatusEvent, change_status};
use serde_json::json;

use super::args::{AssetArgs, DeprecateArgs, StatusResult};
use super::shared::{asset_of, read_manifest, unknown_asset};
use crate::pipeline::status_by;
use crate::store::{StoreError, Writer};
use crate::tools::registry::CallCtx;

pub(super) async fn request_signoff(
    ctx: &CallCtx,
    args: AssetArgs,
) -> Result<(StatusResult, String), ErrorBody> {
    let a = asset_of(ctx, args.project, &args.asset_id).await?;
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    if read_manifest(a.store(), &a.manifest)
        .await
        .map_err(error)?
        .is_none()
    {
        return Err(unknown_asset(ctx, &a));
    }
    let rel = a.manifest.clone();
    let by = status_by(&ctx.session.caller);
    let utc = lil_schema::time::rfc3339(a.store().now_utc());
    let edit = move |m: &mut Manifest| {
        if m.get("asset_id").is_none() {
            return Err(StoreError::NeedsRepair(rel.clone()));
        }
        if m.view().status == Some(Status::InReview) {
            return Ok(());
        }
        // That an approved asset with an open, kept run is new work is `change_status`'s rule.
        change_status(
            m,
            &StatusEvent::RequestSignoff,
            by.clone(),
            None,
            None,
            &utc,
        )
        .map_err(StoreError::InvalidTransition)?;
        Ok(())
    };
    let (after, _) = a
        .store()
        .edit_manifest(&a.manifest, &edit, Writer::of(&ctx.session.caller))
        .await
        .map_err(error)?;
    let status = after
        .view()
        .status
        .unwrap_or(Status::InReview)
        .as_str()
        .to_string();
    ctx.events
        .publish(&a.topic(), json!({"kind": "status", "status": status}));
    let summary = format!("{} is {status}", a.asset_id);
    Ok((StatusResult { status }, summary))
}

pub(super) async fn deprecate(
    ctx: &CallCtx,
    args: DeprecateArgs,
) -> Result<(StatusResult, String), ErrorBody> {
    let a = asset_of(ctx, args.project, &args.asset_id).await?;
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    if read_manifest(a.store(), &a.manifest)
        .await
        .map_err(error)?
        .is_none()
    {
        return Err(unknown_asset(ctx, &a));
    }
    let rel = a.manifest.clone();
    let by = status_by(&ctx.session.caller);
    let utc = lil_schema::time::rfc3339(a.store().now_utc());
    let ev = if args.deprecated {
        StatusEvent::Deprecate
    } else {
        StatusEvent::Undeprecate
    };
    // The status before this call's change, when it made one.
    let previous: Arc<std::sync::Mutex<Option<Option<Status>>>> = Arc::default();
    let seen = previous.clone();
    let edit = move |m: &mut Manifest| {
        *seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        if m.get("asset_id").is_none() {
            return Err(StoreError::NeedsRepair(rel.clone()));
        }
        let from = m.view().status;
        if (from == Some(Status::Deprecated)) == args.deprecated {
            return Ok(());
        }
        change_status(m, &ev, by.clone(), None, None, &utc)
            .map_err(StoreError::InvalidTransition)?;
        *seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(from);
        Ok(())
    };
    // The asset's version lock, as `asset.signoff` holds it from its seal to its manifest
    // edit: a deprecation never lands between the two.
    let guard = a
        .store()
        .version_lock(&a.project, &a.asset_id)
        .lock_owned()
        .await;
    let (after, _) = a
        .store()
        .edit_manifest(&a.manifest, &edit, Writer::of(&ctx.session.caller))
        .await
        .map_err(error)?;
    drop(guard);
    let status = after.view().status.unwrap_or(Status::Planned).as_str();
    let previous = *previous
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(from) = previous {
        let previous = from.map(Status::as_str);
        ctx.events.publish(
            &a.topic(),
            json!({"kind": "deprecated", "deprecated": args.deprecated, "status": status,
                   "previous": previous}),
        );
        ctx.events
            .publish(&a.topic(), json!({"kind": "status", "status": status}));
        ctx.events.publish(
            &format!("project:{}", a.project),
            json!({"kind": "deprecated", "asset_id": a.asset_id, "deprecated": args.deprecated,
                   "status": status, "previous": previous}),
        );
    }
    let status = status.to_string();
    let summary = format!("{} is {status}", a.asset_id);
    Ok((StatusResult { status }, summary))
}
