//! `asset.import` and `inbox.keep`'s import, with their checks: the names Claude Code loads, the
//! same bytes in the workspace, and a name that a redirect leads from ("module docs" below are
//! the parent's).

use std::path::PathBuf;
use std::time::Duration;

use lil_protocol::ErrorBody;
use lil_protocol::codes::CORE_BUG;
use lil_schema::AssetRef;
use serde_json::{Value, json};

use super::args::{ImportArgs, ImportMode, ImportResult, LeftOut};
use super::external::link_external;
use super::shared::{Asset, asset_of, invalid};
use super::staging::{StagedRun, sources, stage_candidate_run, untrusted};
use crate::pipeline::{HandOff, apply_record, merge_warnings};
use crate::projects::REDIRECTS_YAML;
use crate::projects::redirects::{name_of, read_redirects};
use crate::store::{Store, StoreError, Writer, WsPath, names_instruction};
use crate::tools::registry::CallCtx;
use crate::tools::services::AssetServices;

pub(super) async fn import(
    ctx: &CallCtx,
    services: &AssetServices,
    args: ImportArgs,
) -> Result<(ImportResult, String), ErrorBody> {
    let a = asset_of(ctx, args.project, &args.asset_id).await?;
    let asset_type = args.asset_type.trim();
    if asset_type.is_empty() || asset_type.chars().any(char::is_control) {
        return Err(invalid(ctx, "type is one non-empty line".to_string()));
    }
    let files = sources(ctx, services, &a, &args.files)?;
    let who = Writer::of(&ctx.session.caller);
    let include = args.include_instruction_files == Some(true);
    let Kept {
        files,
        positions,
        left_out,
    } = instruction_files(ctx, &a, files, who, include)?;
    let mut warnings = creation_warnings(ctx, &a).await?;
    match args.mode {
        ImportMode::Copy => {
            // Before `stage_candidate_run` takes the asset's version lock, so the wait never
            // holds it.
            let ready = index_ready(&a).await;
            let StagedRun {
                run_id,
                refs,
                names,
                hashes,
            } = stage_candidate_run(ctx, &a, asset_type, &files, None, false, who, None).await?;
            warnings.extend(same_bytes_warnings(&a, ready, &hashes, &positions).await);
            let summary = format!(
                "importing {} file(s) into {} as candidate run {run_id}",
                files.len(),
                a.asset_id
            );
            Ok((
                ImportResult {
                    r#ref: refs[0].clone(),
                    run_id: Some(run_id),
                    handoff: HandOff {
                        refs,
                        ..HandOff::default()
                    },
                    files: untrusted(&names),
                    warnings,
                    left_out,
                },
                summary,
            ))
        }
        ImportMode::LinkExternal => {
            let (mut result, summary) =
                link_external(ctx, &a, asset_type, &files, &positions, warnings, who).await?;
            result.left_out = left_out;
            Ok((result, summary))
        }
    }
}

/// Where an `inbox.keep` file comes from (CORE-179): the trust records' `ref` (the inbox
/// file's workspace path) and the run's `recipe`.
pub(crate) struct InboxOrigin {
    pub r#ref: String,
    pub recipe: Value,
}

/// `inbox.keep`'s import (CORE-179): `asset.import`'s copy path for the one inbox file `source`
/// named `name`, for the caller (CORE-040), its trust record `untrusted` with source `inbox`
/// and the run's `recipe` from `origin`. The operation is recorded before this returns (the
/// inbox marks its entry kept only once it is), so the result is `asset.import`'s with the
/// Record stage's `handoff` and `warnings` in it, as the dispatcher's Record stage would put
/// them; the dispatcher then finds no plan left.
///
/// # Errors
/// `asset.import`'s, and the Record stage's store error.
pub(crate) async fn import_inbox_file(
    ctx: &CallCtx,
    project: Option<String>,
    asset_id: &str,
    asset_type: &str,
    source: PathBuf,
    name: String,
    origin: &InboxOrigin,
) -> Result<(Value, String), ErrorBody> {
    let a = asset_of(ctx, project, asset_id).await?;
    let asset_type = asset_type.trim();
    if asset_type.is_empty() || asset_type.chars().any(char::is_control) {
        return Err(invalid(ctx, "type is one non-empty line".to_string()));
    }
    let who = Writer::of(&ctx.session.caller);
    let mut warnings = creation_warnings(ctx, &a).await?;
    let ready = index_ready(&a).await;
    let files = [(source, name)];
    let StagedRun {
        run_id,
        refs,
        names,
        hashes,
    } = stage_candidate_run(ctx, &a, asset_type, &files, None, false, who, Some(origin)).await?;
    warnings.extend(same_bytes_warnings(&a, ready, &hashes, &[1]).await);
    let summary = format!(
        "imported the inbox file into {} as candidate run {run_id}",
        a.asset_id
    );
    let result = ImportResult {
        r#ref: refs[0].clone(),
        run_id: Some(run_id),
        handoff: HandOff {
            refs,
            ..HandOff::default()
        },
        files: untrusted(&names),
        warnings,
        left_out: Vec::new(),
    };
    let mut structured = serde_json::to_value(&result).expect("an import result serialises");
    let Some(plan) = ctx.record.take() else {
        return Err(ErrorBody::new(
            &CORE_BUG,
            "inbox.keep staged no record. This is a bug in LILITH.",
            ctx.trace_id.clone(),
        ));
    };
    let open = &a.open;
    let today = lil_schema::time::date(open.store.now_utc());
    let recorded = apply_record(
        &open.store,
        &open.index,
        &ctx.events,
        &open.ws.id,
        &today,
        plan,
    )
    .await
    .map_err(|e| e.to_error(&ctx.trace_id))?;
    if let Value::Object(map) = &mut structured {
        map.insert(
            "handoff".into(),
            serde_json::to_value(&recorded.handoff).expect("a hand-off block serialises"),
        );
        merge_warnings(map, recorded.warnings);
    }
    Ok((structured, summary))
}

/// The files an import keeps, the 1-based place of each in the call's `files`, and the files
/// it left out.
struct Kept {
    files: Vec<(PathBuf, String)>,
    positions: Vec<usize>,
    left_out: Vec<LeftOut>,
}

/// CORE-040's rule for the names Claude Code loads, and the store's own names for them
/// ([`names_instruction`]), among an import's `files`: an agent's or a script's import of one
/// fails as a whole, before anything is staged (`store.path_invalid`, reason
/// `instruction_surface`); yours from the app leaves them out and lists them, unless
/// `include`, which imports them as your own write. Leaving every file out is `params.invalid`.
fn instruction_files(
    ctx: &CallCtx,
    a: &Asset,
    files: Vec<(PathBuf, String)>,
    who: Writer,
    include: bool,
) -> Result<Kept, ErrorBody> {
    let mut kept = Kept {
        files: Vec::with_capacity(files.len()),
        positions: Vec::with_capacity(files.len()),
        left_out: Vec::new(),
    };
    for (i, (source, name)) in files.into_iter().enumerate() {
        if !names_instruction(&name) || (who == Writer::Owner && include) {
            kept.files.push((source, name));
            kept.positions.push(i + 1);
            continue;
        }
        if who != Writer::Owner {
            let e = StoreError::InstructionSurface {
                path: format!("{}/{name}", a.dir),
                component: name,
            };
            return Err(e.to_error(&ctx.trace_id));
        }
        kept.left_out.push(LeftOut {
            name,
            reason: "instruction_surface".to_string(),
            untrusted: true,
        });
    }
    if kept.files.is_empty() {
        let mut error = invalid(
            ctx,
            "every file is named like Claude Code's instructions or settings, so all were left \
             out; import them again with include_instruction_files: true"
                .to_string(),
        );
        error.data = Some(json!({
            "reason": "instruction_surface",
            "left_out": kept.left_out,
        }));
        return Err(error);
    }
    Ok(kept)
}

/// The warning of an import that creates an asset onto a redirect's `from` (module docs).
async fn creation_warnings(ctx: &CallCtx, a: &Asset) -> Result<Vec<String>, ErrorBody> {
    if a.store()
        .read(&a.manifest)
        .await
        .map_err(|e| e.to_error(&ctx.trace_id))?
        .is_some()
    {
        return Ok(Vec::new());
    }
    Ok(takeover_warnings(a).await)
}

/// How long `asset.import`'s same-bytes check (CORE-168) waits for the index's first run of
/// the workspace (`Index::ready_result`) before it gives up and says the check wasn't made:
/// long enough for a small workspace just opened, short enough that an import made while a
/// big one is still being indexed isn't held up for it.
const SAME_BYTES_WAIT: Duration = Duration::from_secs(5);

/// Waits, at most [`SAME_BYTES_WAIT`], for the index's first run of the workspace, for the
/// same-bytes check. `Err` says why the check can't be made: the run isn't done in time, or the
/// index failed. A copy import waits before it takes the asset's version lock.
pub(super) async fn index_ready(a: &Asset) -> Result<(), String> {
    match tokio::time::timeout(SAME_BYTES_WAIT, a.open.index.ready_result()).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("the workspace is still being indexed".to_string()),
    }
}

/// CORE-168's warning (Appendix H "Duplicates") for each of `hashes` (bare hex, in file order)
/// that a sealed or candidate file in the workspace already has: "same bytes as <ref> (file
/// <n>)", the first such file's ref, a sealed one first (`Index::same_bytes`), and `n` the
/// file's 1-based place in the call's `files` (`positions`, one per hash: a file left out
/// keeps its place; its name is untrusted text), when the index was `ready`
/// ([`index_ready`]); this never waits. It never blocks the import: an index that wasn't ready,
/// or that can't answer, is one warning saying the check wasn't made (after the warnings
/// already found, when it fails part-way).
pub(super) async fn same_bytes_warnings(
    a: &Asset,
    ready: Result<(), String>,
    hashes: &[String],
    positions: &[usize],
) -> Vec<String> {
    let index = &a.open.index;
    let unchecked = |why: String| {
        tracing::warn!(why, "the index can't say whether imported bytes are new");
        format!("whether the workspace already has these files' bytes wasn't checked: {why}")
    };
    if let Err(why) = ready {
        return vec![unchecked(why)];
    }
    let mut warnings = Vec::new();
    for (sha256, n) in hashes.iter().zip(positions) {
        match index.same_bytes(sha256).await {
            Ok(Some(path)) => {
                if let Some(r) = file_ref(&a.open.ws.id, &path) {
                    warnings.push(format!("same bytes as {r} (file {n})"));
                }
            }
            Ok(None) => {}
            Err(e) => {
                warnings.push(unchecked(e.to_string()));
                break;
            }
        }
    }
    warnings
}

/// The ref of a sealed or candidate file at the workspace path `path`
/// (`lil://<ws>/<project>/<asset>@<version>`, or `…@candidate/<run>/<file>`); `None` for any
/// other path.
fn file_ref(ws_id: &str, path: &WsPath) -> Option<String> {
    let parts: Vec<&str> = path.as_str().split('/').collect();
    let (project, asset) = (parts.get(1)?.to_string(), parts.get(3)?.to_string());
    let r = match crate::index::kind_of(path) {
        crate::index::FileKind::Sealed => AssetRef::Sealed {
            ws: ws_id.to_string(),
            project,
            asset,
            version: parts[4].get(1..)?.parse().ok()?,
            sha256: None,
        },
        crate::index::FileKind::Candidate => AssetRef::Candidate {
            ws: ws_id.to_string(),
            project,
            asset,
            run: parts[5].to_string(),
            file: parts[6..].join("/"),
        },
        _ => return None,
    };
    Some(r.to_string())
}

/// ARCH-125's warning when the asset's name is some redirect's `from` (old refs to it will
/// now reach this asset), or that it couldn't be checked: for an import that creates the asset
/// and for an accepted move onto that name.
pub(super) async fn takeover_warnings(a: &Asset) -> Vec<String> {
    takeover_warnings_for(a.store(), &a.project, &a.asset_id).await
}

/// [`takeover_warnings`] for `project`/`asset_id` of `store`: also for a whole asset restored
/// under a new id (`trash.restore {to}`).
pub(in crate::tools) async fn takeover_warnings_for(
    store: &Store,
    project: &str,
    asset_id: &str,
) -> Vec<String> {
    let name = (project.to_string(), asset_id.to_string());
    match read_redirects(store).await {
        Ok(redirects) if redirects.iter().any(|r| r.from == name) => vec![format!(
            "Old refs to {} will now reach this asset ({REDIRECTS_YAML}).",
            name_of(&name)
        )],
        Ok(_) => Vec::new(),
        Err(e) => {
            tracing::warn!(error = %e, "registry/redirects.yaml can't be read for an import");
            vec![format!(
                "{REDIRECTS_YAML} couldn't be read, so whether old refs to {} will now reach this asset wasn't checked: {e}",
                name_of(&name)
            )]
        }
    }
}
