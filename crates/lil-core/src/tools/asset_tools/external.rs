//! Files an asset links outside the workspace: `asset.import` with `mode: link_external`,
//! `asset.collect`, and the refusal of an asset that still has some ("module docs" below are the
//! parent's).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use lil_protocol::codes::{ASSET_LINK_EXTERNAL, REF_HASH_MISMATCH};
use lil_protocol::{AgentHint, ErrorBody, Fix, UiAction};
use lil_schema::{Manifest, SCHEME, Status, StatusEvent, change_status};
use serde_json::{Value, json};

use super::args::{AssetArgs, CollectResult, ImportResult};
use super::import::{index_ready, same_bytes_warnings};
use super::shared::{Asset, asset_of, invalid, named, read_manifest, unknown_asset};
use super::staging::{StagedRun, sources, stage_candidate_run, untrusted};
use crate::pipeline::candidate::damaged;
use crate::pipeline::{HandOff, status_by};
use crate::store::{StoreError, Writer, WsPath, instruction_ok};
use crate::tools::registry::CallCtx;
use crate::tools::services::AssetServices;

/// `asset.import` with `mode: link_external` (module docs), for `who`; `positions` are the
/// files' places in the call's `files`.
pub(super) async fn link_external(
    ctx: &CallCtx,
    a: &Asset,
    asset_type: &str,
    files: &[(PathBuf, String)],
    positions: &[usize],
    mut warnings: Vec<String>,
    who: Writer,
) -> Result<(ImportResult, String), ErrorBody> {
    let store = a.store();
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    let mut linked = Vec::with_capacity(files.len());
    for (source, _) in files {
        let sha256 = store.hash_outside(source).await.map_err(error)?;
        linked.push((source.display().to_string(), sha256));
    }
    let hashes: Vec<String> = linked.iter().map(|(_, h)| h.clone()).collect();
    let ready = index_ready(a).await;
    warnings.extend(same_bytes_warnings(a, ready, &hashes, positions).await);
    let uuid = store.ids().uuid();
    let (project, asset_id, asset_type) = (
        a.project.clone(),
        a.asset_id.clone(),
        asset_type.to_string(),
    );
    let by = status_by(&ctx.session.caller);
    let utc = lil_schema::time::rfc3339(store.now_utc());
    let rel = a.manifest.clone();
    // Whether the edit, as last applied, made the manifest: the store may apply it again on a
    // manifest another writer made in between, which clears it.
    let created = AtomicBool::new(false);
    let made = &created;
    let edit = move |m: &mut Manifest| {
        made.store(false, Ordering::SeqCst);
        if damaged(m) {
            return Err(StoreError::NeedsRepair(rel.clone()));
        }
        if m.get("asset_id").is_none() {
            *m = Manifest::new(&project, &asset_id, &asset_type, &uuid);
            made.store(true, Ordering::SeqCst);
        }
        let mut list = match m.get("external") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(list)) => list.clone(),
            Some(_) => {
                return Err(StoreError::NeedsRepair(WsPath::from_disk(format!(
                    "projects/{project}/assets/{asset_id}/{asset_id}.manifest.json"
                ))));
            }
        };
        for (path, sha256) in &linked {
            let entry = json!({"path": path, "sha256": sha256});
            match list.iter_mut().find(|e| {
                e.get("path")
                    .and_then(Value::as_str)
                    .is_some_and(|p| p.eq_ignore_ascii_case(path))
            }) {
                Some(existing) => *existing = entry,
                None => list.push(entry),
            }
        }
        m.set("external", Value::Array(list));
        if m.view().status.unwrap_or(Status::Planned) == Status::Planned {
            change_status(m, &StatusEvent::StartWork, by.clone(), None, None, &utc)
                .map_err(StoreError::InvalidTransition)?;
        }
        Ok(())
    };
    store
        .edit_manifest(&a.manifest, &edit, who)
        .await
        .map_err(error)?;
    if created.load(Ordering::SeqCst) {
        ctx.events.publish(&a.topic(), json!({"kind": "created"}));
    }
    ctx.events.publish(&a.topic(), json!({"kind": "manifest"}));
    let names: Vec<String> = files.iter().map(|(_, n)| n.clone()).collect();
    let summary = format!(
        "linked {} external file(s) to {}; collect them before sign-off",
        files.len(),
        a.asset_id
    );
    Ok((
        ImportResult {
            r#ref: format!("{SCHEME}{}/{}/{}", a.open.ws.id, a.project, a.asset_id),
            run_id: None,
            handoff: HandOff::default(),
            files: untrusted(&names),
            warnings,
            left_out: Vec::new(),
        },
        summary,
    ))
}

pub(super) async fn collect(
    ctx: &CallCtx,
    services: &AssetServices,
    args: AssetArgs,
) -> Result<(CollectResult, String), ErrorBody> {
    let a = asset_of(ctx, args.project, &args.asset_id).await?;
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    let Some(m) = read_manifest(a.store(), &a.manifest).await.map_err(error)? else {
        return Err(unknown_asset(ctx, &a));
    };
    let view = m.view();
    if view.external.is_empty() {
        return Err(invalid(
            ctx,
            "This asset has no link-external files to collect".to_string(),
        )
        .about(named(&a.project, &a.asset_id)));
    }
    let paths: Vec<String> = view.external.iter().map(|e| e.path.clone()).collect();
    let files = sources(ctx, services, &a, &paths)?;
    // CORE-040 (P4b-R29): the copies are the caller's writes, checked before anything is
    // staged and named as the file in the asset's folder.
    let who = Writer::of(&ctx.session.caller);
    for (_, name) in &files {
        instruction_ok(&a.dir.join(name).map_err(error)?, who).map_err(error)?;
    }
    let mut expected = HashMap::new();
    for ((source, name), recorded) in files.iter().zip(&view.external) {
        let found = a.store().hash_outside(source).await.map_err(error)?;
        if found != recorded.sha256 {
            let mut e = ErrorBody::new(
                &REF_HASH_MISMATCH,
                "A link-external file changed since it was linked: its SHA-256 differs from \
                 the recorded one. Check the file, then link it again.",
                ctx.trace_id.clone(),
            );
            e.data = Some(json!({
                "path": recorded.path,
                "expected": recorded.sha256,
                "found": found,
            }));
            return Err(e);
        }
        expected.insert(name.clone(), found);
    }
    let asset_type = view.asset_type.unwrap_or_else(|| "file".to_string());
    let StagedRun {
        run_id,
        refs,
        names,
        ..
    } = stage_candidate_run(
        ctx,
        &a,
        &asset_type,
        &files,
        Some(&expected),
        true,
        who,
        None,
    )
    .await?;
    let summary = format!(
        "collecting {} file(s) into {} as candidate run {run_id}",
        files.len(),
        a.asset_id
    );
    Ok((
        CollectResult {
            run_id,
            handoff: HandOff {
                refs,
                ..HandOff::default()
            },
            files: untrusted(&names),
            warnings: Vec::new(),
        },
        summary,
    ))
}

/// `asset.link_external` for an asset that still links files outside the workspace.
pub(super) fn link_external_refusal(ctx: &CallCtx, a: &Asset) -> ErrorBody {
    let mut e = ErrorBody::new(
        &ASSET_LINK_EXTERNAL,
        "This asset links files outside the workspace; collect them into the workspace before \
         signing it off.",
        ctx.trace_id.clone(),
    )
    .about(named(&a.project, &a.asset_id));
    e.fix = Some(Fix {
        ui_action: UiAction {
            id: "asset.collect".to_string(),
            label: "Collect into workspace".to_string(),
        },
        agent_hint: Some(AgentHint {
            tool: "asset.collect".to_string(),
            arguments: json!({"project": a.project, "asset_id": a.asset_id}),
        }),
        user_hint: None,
    });
    e
}
