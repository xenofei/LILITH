//! `asset.restore_version` ("module docs" below are the parent's).

use std::path::PathBuf;
use std::sync::Arc;

use lil_protocol::ErrorBody;
use lil_protocol::codes::{ASSET_UNKNOWN, CORE_BUG, STORE_HASH_CONFLICT, VERSION_EXISTS};
use lil_schema::{Manifest, Version};
use serde_json::{Value, json};

use super::args::{BumpArg, RestoreArgs, RestoreResult, SignoffResult};
use super::external::link_external_refusal;
use super::shared::{
    Asset, asset_of, conflict, invalid, named, read_manifest, traced, unknown_asset,
};
use super::signoff::{SignoffCall, signoff_locked};
use crate::pipeline::signoff::OtherRuns;
use crate::pipeline::{
    SignedOffBy, SignoffRecord, actor_of, add_restored_run, plan_signoff_with, restored_run,
};
use crate::store::{
    CommitOp, ManifestEdit, OutputMove, SNAPSHOT, StagingHandle, StoreError, VersionDir, Writer,
    WsPath, instruction_ok, path_key,
};
use crate::tools::registry::CallCtx;
use crate::tools::services::AssetServices;

/// One file of a version a restore copies: its path inside the version folder, its
/// workspace-relative and absolute paths, and the SHA-256 it must have (its `hashes` entry;
/// for a version with none, the file's own).
struct RestoreFile {
    inside: String,
    rel: WsPath,
    path: PathBuf,
    sha256: String,
}

/// The files of version `old` a restore copies (CORE-177; module docs): each top-level file
/// and each `source/**` file, the snapshot left out. For a version with `hashes` entries the
/// folder must hold exactly its recorded files, compared by [`path_key`]: a recorded file
/// that is missing, or a file that was never recorded, is `store.hash_conflict` naming it (the
/// sealed folder was changed outside the suite). A version with no entries (a true legacy
/// version) gives the files there are, each with its own hash.
async fn restore_files(
    ctx: &CallCtx,
    a: &Asset,
    m: &Manifest,
    old: &VersionDir,
) -> Result<Vec<RestoreFile>, ErrorBody> {
    let store = a.store();
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    let listed: Vec<(String, PathBuf)> = store
        .version_files(&old.dir)
        .await
        .map_err(error)?
        .into_iter()
        .filter(|(inside, _)| inside != SNAPSHOT)
        .collect();
    let prefix = path_key(&format!("v{}/", old.version));
    let skip = prefix.chars().count();
    let recorded: Vec<(String, String)> = m
        .view()
        .hashes
        .into_iter()
        .filter(|(key, _)| path_key(key).starts_with(&prefix))
        .map(|(key, hex)| (key.chars().skip(skip).collect(), hex))
        .collect();
    let changed = |inside: &str, why: &str| -> ErrorBody {
        let shown = old
            .dir
            .join(inside)
            .map_or_else(|_| inside.to_string(), |rel| rel.to_string());
        ErrorBody::new(
            &STORE_HASH_CONFLICT,
            format!(
                "The sealed version {} was changed outside LILITH, so it can't be restored as \
                 it was; a file {why}: `{shown}`",
                old.version
            ),
            ctx.trace_id.clone(),
        )
    };
    let same = |a: &str, b: &str| path_key(a) == path_key(b);
    if !recorded.is_empty() {
        if let Some((inside, _)) = recorded
            .iter()
            .find(|(inside, _)| !listed.iter().any(|(l, _)| same(l, inside)))
        {
            return Err(changed(
                inside,
                "is recorded but isn't in the version's folder",
            ));
        }
        if let Some((inside, _)) = listed
            .iter()
            .find(|(l, _)| !recorded.iter().any(|(inside, _)| same(l, inside)))
        {
            return Err(changed(
                inside,
                "is in the version's folder but was never recorded",
            ));
        }
    }
    let mut files = Vec::with_capacity(listed.len());
    for (inside, path) in listed
        .into_iter()
        .filter(|(inside, _)| !inside.contains('/') || inside.starts_with("source/"))
    {
        let rel = old.dir.join(&inside).map_err(error)?;
        let sha256 = match recorded.iter().find(|(r, _)| same(r, &inside)) {
            Some((_, hex)) => hex.clone(),
            None => match store.hash(&rel).await.map_err(error)? {
                Some(hex) => hex,
                None => return Err(changed(&inside, "can't be read")),
            },
        };
        files.push(RestoreFile {
            inside,
            rel,
            path,
            sha256,
        });
    }
    Ok(files)
}

/// The files `files` of a version copied into the handle `h` for the run `run_id`
/// (CORE-177), writable, each checked against its SHA-256, as `who`. Each copy goes into
/// `staged` as it is made, so a refusal can remove them ([`Store::discard_staged`]). Returns
/// the moves into `candidates/<run_id>/`.
///
/// [`Store::discard_staged`]: crate::store::Store::discard_staged
async fn stage_restore(
    a: &Asset,
    h: &StagingHandle,
    files: &[RestoreFile],
    run_id: &str,
    staged: &mut Vec<(PathBuf, String)>,
    who: Writer,
) -> Result<Vec<OutputMove>, StoreError> {
    let store = a.store();
    let mut outputs = Vec::with_capacity(files.len());
    for (i, f) in files.iter().enumerate() {
        let (copy, sha256) = store
            .stage_copy_writable(h, &f.path, &format!("f{i}"), who)
            .await?;
        staged.push((copy.clone(), sha256.clone()));
        if sha256 != f.sha256 {
            return Err(StoreError::Changed {
                path: f.rel.clone(),
                expected: f.sha256.clone(),
                found: sha256,
            });
        }
        let to = a.dir.join(&format!("candidates/{run_id}/{}", f.inside))?;
        outputs.push(OutputMove { from: copy, to });
    }
    Ok(outputs)
}

/// The open run a failed restore of `from` left (CORE-177): `restored_from` is `from`, and
/// its `target_version` has a sealed folder that nothing records (not the approved version,
/// no run's sign-off, no override) and is above the approved version, so adopting it never
/// moves the approved version back (a leftover at or below it is left as it is, and the
/// restore makes a new run). Its id and that version.
fn leftover_restore(
    m: &Manifest,
    from: Version,
    versions: &[VersionDir],
) -> Option<(String, Version)> {
    let view = m.view();
    let recorded = |v: Version| {
        view.approved_version == Some(v)
            || view.candidate_runs.iter().any(|r| {
                r.signed_off.as_ref().is_some_and(|s| {
                    s.version == v
                        || s.overrides_auto_pick
                            .as_ref()
                            .is_some_and(|o| o.version == v)
                })
            })
    };
    view.candidate_runs
        .iter()
        .filter(|r| r.is_open())
        .filter(|r| r.restored_from == Some(from))
        .find_map(|r| {
            let target = r.target_version?;
            let above = view
                .approved_version
                .is_none_or(|approved| target > approved);
            (above && versions.iter().any(|v| v.version == target) && !recorded(target))
                .then(|| (r.run_id.clone(), target))
        })
}

/// Leaves the `restored` event for after the Record stage (`RecordSlot::after`; never when it
/// fails), after any work already left there, and makes the result.
fn restored(
    ctx: &CallCtx,
    (topic, asset_id): (String, String),
    from: Version,
    signed: SignoffResult,
) -> (RestoreResult, String) {
    let earlier = ctx.record.take_after();
    let (events, data) = (
        ctx.events.clone(),
        json!({"kind": "restored", "version": signed.version, "restored_from": from.to_string()}),
    );
    ctx.record.after(Box::pin(async move {
        if let Some(earlier) = earlier {
            earlier.await;
        }
        events.publish(&topic, data);
    }));
    let summary = format!("restored {asset_id} {from} as {}", signed.version);
    (
        RestoreResult {
            r#ref: signed.r#ref,
            version: signed.version,
            restored_from: from.to_string(),
            handoff: signed.handoff,
            warnings: signed.warnings,
        },
        summary,
    )
}

/// `{kind: "restore_failed", version, error: {code}}` on the asset's topic:
/// a restore of `version` (the version asked for) that started on a known asset and failed,
/// whether in the tool or in its Record stage. No paths and no names: the code only.
fn restore_failed(events: &crate::events::EventBus, topic: &str, version: &str, code: &str) {
    events.publish(
        topic,
        json!({"kind": "restore_failed", "version": version, "error": {"code": code}}),
    );
}

pub(super) async fn restore_version(
    ctx: &CallCtx,
    services: &AssetServices,
    args: RestoreArgs,
) -> Result<(RestoreResult, String), ErrorBody> {
    let Ok(from) = args.version.parse::<Version>() else {
        return Err(invalid(
            ctx,
            "version names a sealed version, as major.minor.patch".to_string(),
        ));
    };
    let a = asset_of(ctx, args.project.clone(), &args.asset_id).await?;
    // From here every failure is told on the asset's topic, the Record stage's too: an app
    // that lost the call's answer reads it there.
    let topic = a.topic();
    let asked = args.version.clone();
    match restore_asset(ctx, services, a, from, args).await {
        Ok(done) => {
            let (events, topic) = (ctx.events.clone(), topic);
            ctx.record.on_failed(Box::new(move |code: &str| {
                restore_failed(&events, &topic, &asked, code);
            }));
            Ok(done)
        }
        Err(e) => {
            restore_failed(&ctx.events, &topic, &asked, &e.code);
            Err(e)
        }
    }
}

/// `asset.restore_version` on the asset `a`, its version `from` parsed (CORE-177).
async fn restore_asset(
    ctx: &CallCtx,
    services: &AssetServices,
    a: Asset,
    from: Version,
    args: RestoreArgs,
) -> Result<(RestoreResult, String), ErrorBody> {
    let store = a.store().clone();
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    let Some(m) = read_manifest(&store, &a.manifest).await.map_err(error)? else {
        return Err(unknown_asset(ctx, &a));
    };
    if !m.view().external.is_empty() {
        return Err(link_external_refusal(ctx, &a));
    }
    // CORE-177: the pre-flight, the copies, the run and the seal under one hold of the version
    // lock, to the end of the Record stage.
    let guard = store
        .version_lock(&a.project, &a.asset_id)
        .lock_owned()
        .await;
    let Some(m) = read_manifest(&store, &a.manifest).await.map_err(error)? else {
        return Err(unknown_asset(ctx, &a));
    };
    if !m.view().external.is_empty() {
        return Err(link_external_refusal(ctx, &a));
    }

    // 1. The pre-flight: nothing is staged or written until it passes.
    let versions = store
        .versions(&a.project, &a.asset_id)
        .await
        .map_err(error)?;
    // A sealed folder the manifest records nowhere is no version to restore. The list keeps
    // it for the rest: a leftover's target and a taken folder are found on disk.
    let Some(old) = versions.iter().find(|v| v.version == from && !v.unrecorded) else {
        return Err(ErrorBody::new(
            &ASSET_UNKNOWN,
            format!("The asset has no version {from}; asset.get lists its versions."),
            ctx.trace_id.clone(),
        )
        .about(named(&a.project, &a.asset_id)));
    };
    // The old sign-off, from the version's snapshot: none for a legacy version, and one that
    // doesn't parse is `manifest.needs_repair`.
    let snapshot_rel = old.dir.join(SNAPSHOT).map_err(error)?;
    let snapshot = match store.read(&snapshot_rel).await.map_err(error)? {
        None => None,
        Some(bytes) => Some(
            std::str::from_utf8(&bytes)
                .ok()
                .and_then(|text| Manifest::parse(text).ok())
                .map(|(s, _)| s)
                .ok_or_else(|| error(StoreError::NeedsRepair(snapshot_rel.clone())))?,
        ),
    };
    let files = restore_files(ctx, &a, &m, old).await?;
    // CORE-040 (P4b-R29): the copies are the caller's writes, so an agent can't restore a
    // version that holds an instruction file, named as the file in the asset's folder.
    let who = Writer::of(&ctx.session.caller);
    for f in &files {
        instruction_ok(&a.dir.join(&f.inside).map_err(error)?, who).map_err(error)?;
    }
    let listed: Vec<(String, String)> = files
        .iter()
        .map(|f| (f.inside.clone(), f.sha256.clone()))
        .collect();
    let now = store.now_utc();
    let actor = actor_of(&ctx.session.caller);
    let bump = args.bump.unwrap_or(BumpArg::Minor);
    let names = (a.topic(), a.asset_id.clone());

    // 2. A failed restore's run whose seal made its version: finished as that version (the
    // seal adopts the folder, ruling P2b-R31), never a new run.
    if let Some((run_id, target)) = leftover_restore(&m, from, &versions) {
        let chosen = restored_run(snapshot.as_ref(), from, &run_id, &listed, &actor, now).chosen;
        let record = SignoffRecord {
            overrides: None,
            restored_from: Some(from),
            at: Some(target),
            other_runs: OtherRuns::Leave,
        };
        let call = SignoffCall {
            run_id,
            bump: Some(bump),
            keep_runs: Vec::new(),
            review_view: None,
        };
        let (signed, _) = signoff_locked(ctx, services, a, guard, chosen, call, record).await?;
        return Ok(restored(ctx, names, from, signed));
    }

    // The version: the bump on the approved version, or on the highest version folder when
    // none is approved; its folder must not exist.
    let base = m
        .view()
        .approved_version
        .or_else(|| versions.iter().map(|v| v.version).max())
        .unwrap_or(from);
    let version = base.bump(bump.into());
    if versions.iter().any(|v| v.version == version) {
        return Err(ErrorBody::new(
            &VERSION_EXISTS,
            format!(
                "Version {version} of the asset has a folder already; confirm another bump. \
                 The folder: `v{version}/`"
            ),
            ctx.trace_id.clone(),
        )
        .about(named(&a.project, &a.asset_id)));
    }
    let run_id = store
        .next_run_id(&a.dir, Some(&m), now)
        .await
        .map_err(error)?;
    let restored_from = restored_run(snapshot.as_ref(), from, &run_id, &listed, &actor, now);
    let mut run = restored_from.run.clone();
    run.insert("target_version".into(), Value::from(version.to_string()));
    let record = SignoffRecord {
        overrides: None,
        restored_from: Some(from),
        at: Some(version),
        other_runs: OtherRuns::Leave,
    };
    // The sign-off as a dry run: status, version and empty-choice refusals, nothing written.
    let mut planned = m.clone();
    add_restored_run(&mut planned, &run, from)
        .map_err(|why| ErrorBody::new(&CORE_BUG, why, ctx.trace_id.clone()))?;
    plan_signoff_with(
        &planned,
        &run_id,
        &restored_from.chosen,
        Some(bump.into()),
        &[],
        &SignedOffBy::caller(&ctx.session.caller),
        &record,
        now,
    )
    .map_err(|e| traced(ctx, e))?;

    // 3. The copies, then the run.
    let handle = store.staging_handle().await.map_err(error)?;
    let mut staged = Vec::new();
    let outputs = match stage_restore(&a, &handle, &files, &run_id, &mut staged, who).await {
        Ok(outputs) => outputs,
        Err(e) => {
            store.discard_staged(&handle, &staged).await;
            let _ = store.release_handle(handle).await;
            return Err(error(e));
        }
    };
    let rel = a.manifest.clone();
    let edit: ManifestEdit = Arc::new(move |m: &mut Manifest| {
        add_restored_run(m, &run, from).map_err(|why| {
            tracing::warn!(path = %rel, why = %why, "the manifest changed during a restore");
            conflict(&rel)
        })
    });
    let committed = store
        .commit(CommitOp {
            outputs,
            moved: Vec::new(),
            removed: Vec::new(),
            manifest: Some((a.manifest.clone(), edit)),
            job_line: None,
            progress: None,
            who,
        })
        .await;
    if committed.is_err() {
        store.discard_staged(&handle, &staged).await;
    }
    let _ = store.release_handle(handle).await;
    committed.map_err(error)?;

    // 4. The sign-off.
    let call = SignoffCall {
        run_id,
        bump: Some(bump),
        keep_runs: Vec::new(),
        // A restore writes no pick-log line.
        review_view: None,
    };
    let (signed, _) =
        signoff_locked(ctx, services, a, guard, restored_from.chosen, call, record).await?;
    Ok(restored(ctx, names, from, signed))
}
